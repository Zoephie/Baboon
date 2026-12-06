//! Blam! import-pipeline panel state and asset-folder detection.
//! It owns this focused support concern; the panel's presentation lives in `import::blam_pane`, the workflow in `import::blam_workflow`, and the importers in `blam-tags`.

use super::*;

/// Which of the conventional tool source folders exist under the asset's data
/// folder. Each maps to one importable tag group: `render` (render_model),
/// `collision` (collision_model), `physics` (physics_model), and `structure`
/// (structure_bsp).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct BlamFolderScan {
    pub(in crate::app) render: bool,
    pub(in crate::app) collision: bool,
    pub(in crate::app) physics: bool,
    pub(in crate::app) structure: bool,
}

pub(in crate::app) fn detect_blam_folders(asset_folder: &Path) -> BlamFolderScan {
    BlamFolderScan {
        render: asset_folder.join("render").is_dir(),
        collision: asset_folder.join("collision").is_dir(),
        physics: asset_folder.join("physics").is_dir(),
        structure: asset_folder.join("structure").is_dir(),
    }
}

/// The pane key the Blam! import panel occupies in a kit's `tag_tree`.
///
/// Like [`BITMAP_LIBRARY_KEY`], a `tool:`-prefixed key no tag can have: the
/// pane rides the tag-tile layout — draggable, splittable, resizable — while
/// resolving to no document, so the close path finds nothing dirty and the
/// session writer skips it.
pub(in crate::app) const BLAM_KEY: &str = "tool:blam";

pub(in crate::app) const BLAM_TITLE: &str = "Blam!";

/// How a Blam! log line is painted: plain progress, a pipeline that landed,
/// or one that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum BlamLogKind {
    Info,
    Good,
    Error,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct BlamLogLine {
    pub(in crate::app) kind: BlamLogKind,
    pub(in crate::app) text: String,
}

/// Keeps a runaway log from growing without bound; imports emit a handful of
/// lines each, so this is a backstop, not a working limit.
const BLAM_LOG_CAP: usize = 1000;

pub(in crate::app) struct BlamUiState {
    /// Asset folder relative to the kit's `data` folder, backslash form, the
    /// same shape tool commands take.
    pub(in crate::app) asset_path: String,
    /// The asset path the folder scan last ran against. `None` forces a rescan
    /// on the next frame the panel draws, so ticks follow the typed path
    /// without touching the disk every frame.
    pub(in crate::app) scanned_path: Option<String>,
    pub(in crate::app) scan: BlamFolderScan,
    pub(in crate::app) import_render: bool,
    pub(in crate::app) import_collision: bool,
    pub(in crate::app) import_physics: bool,
    pub(in crate::app) import_structure: bool,
    pub(in crate::app) import_prt: bool,
    /// An import is running on a worker thread; the Import button is held
    /// down until its result message lands.
    pub(in crate::app) running: bool,
    /// The kit's `source_session` when the running import started. The
    /// worker writes tags to disk whatever happens on the UI side, so its
    /// result is applied unless the source itself was replaced; a moved
    /// generation (a refresh, a new tag) does not make it stale.
    pub(in crate::app) run_session: u64,
    /// Shown in the panel's status bar: the current step while an import
    /// runs, a short tally once it lands.
    pub(in crate::app) status: String,
    /// The pane's log window: every step of the current (or last) import,
    /// cleared when a new one starts.
    /// Oldest first, capped at `BLAM_LOG_CAP`; a deque so dropping the
    /// oldest line is not a shift of every line after it.
    pub(in crate::app) log: std::collections::VecDeque<BlamLogLine>,
}

impl Default for BlamUiState {
    fn default() -> Self {
        Self {
            asset_path: String::new(),
            scanned_path: None,
            scan: BlamFolderScan::default(),
            import_render: false,
            import_collision: false,
            import_physics: false,
            import_structure: false,
            // PRT rides along with a render import whenever one runs.
            import_prt: true,
            running: false,
            run_session: 0,
            status: "Ready".to_owned(),
            log: std::collections::VecDeque::new(),
        }
    }
}

impl BlamUiState {
    /// Re-detect the asset's source folders and re-seed the tick boxes from
    /// what is actually on disk: a present folder starts ticked, a missing one
    /// is unticked (and the panel disables it).
    pub(in crate::app) fn rescan(&mut self, asset_folder: &Path) {
        self.scan = detect_blam_folders(asset_folder);
        self.import_render = self.scan.render;
        self.import_collision = self.scan.collision;
        self.import_physics = self.scan.physics;
        self.import_structure = self.scan.structure;
        self.scanned_path = Some(self.asset_path.trim().to_owned());
    }

    pub(in crate::app) fn anything_selected(&self) -> bool {
        self.import_render || self.import_collision || self.import_physics || self.import_structure
    }

    pub(in crate::app) fn push_log(&mut self, kind: BlamLogKind, text: String) {
        if self.log.len() >= BLAM_LOG_CAP {
            self.log.pop_front();
        }
        self.log.push_back(BlamLogLine { kind, text });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::browser::{BITMAP_LIBRARY_KEY, MODEL_LIBRARY_KEY};

    fn unique_temp_dir(name: &str) -> PathBuf {
        crate::core::test_kits::unique_temp_path(name)
    }

    #[test]
    fn detection_reads_only_the_folders_that_exist() {
        let root = unique_temp_dir("blam-scan");
        std::fs::create_dir_all(root.join("render")).unwrap();
        std::fs::create_dir_all(root.join("physics")).unwrap();
        // A stray *file* named like a source folder is not a source folder.
        std::fs::write(root.join("collision"), b"not a folder").unwrap();

        let scan = detect_blam_folders(&root);
        assert_eq!(
            scan,
            BlamFolderScan {
                render: true,
                collision: false,
                physics: true,
                structure: false,
            }
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_blam_pane_key_cannot_collide_with_a_tag_key() {
        assert!(BLAM_KEY.starts_with("tool:"));
        for prefix in ["cache:", "ublock:"] {
            assert!(!BLAM_KEY.starts_with(prefix));
        }
        assert_ne!(BLAM_KEY, BITMAP_LIBRARY_KEY);
        assert_ne!(BLAM_KEY, MODEL_LIBRARY_KEY);
    }

    #[test]
    fn rescan_seeds_ticks_from_the_scan() {
        let root = unique_temp_dir("blam-rescan");
        std::fs::create_dir_all(root.join("collision")).unwrap();

        let mut state = BlamUiState {
            import_render: true,
            asset_path: "objects\\test".to_owned(),
            ..Default::default()
        };
        state.rescan(&root);

        assert!(!state.import_render, "missing render folder must untick");
        assert!(state.import_collision);
        assert!(!state.import_physics);
        assert!(!state.import_structure);
        assert_eq!(state.scanned_path.as_deref(), Some("objects\\test"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
