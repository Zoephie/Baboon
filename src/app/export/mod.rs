//! Getting things out of tags: raw tags, bitmaps and their source images,
//! sounds, geometry, animations, import info, shader and script sources,
//! JSON and reference dumps, one tag at a time or a whole folder or
//! container, and the windows that choose what and where.

use super::*;
use crate::app::shell::{ContainerDumpJob, WorkerMessage, spawn_export, spawn_worker};
use crate::app::kits::{KitId, KitStamp};
use crate::app::editor::material::clean_field_key;
use crate::app::references::dependency_entry_reference_path;
use crate::app::editor::clean_field_name;
use crate::app::browser::{
    ExtractKind, ExtractTargetPrompt, is_bitmap_tag, is_hlsl_include_group, is_hlsl_include_tag,
    is_material_shader_group, native_display_path, tag_display_parent, tag_file_name,
    tag_file_stem, tag_json_relative_path,
};
use std::fmt::Write as _;

pub(super) mod bitmap;
pub(super) mod container_dump;
pub(super) mod geometry;
pub(super) mod import_info;
pub(super) mod json;
pub(super) mod references;
pub(super) mod scripts;
pub(in crate::app) mod string_lists;
pub(in crate::app) mod string_list_window;
pub(in crate::app) mod string_transfer;
pub(super) mod shader_source;
pub(in crate::app) mod sound_extract;
pub(in crate::app) mod extract_target_window;
pub(in crate::app) mod container_dump_confirm;
pub(in crate::app) mod extract;

pub(super) use bitmap::*;
pub(super) use container_dump::*;
pub(super) use geometry::*;
pub(super) use import_info::*;
pub(super) use json::*;
pub(super) use references::*;
pub(super) use scripts::*;
pub(super) use shader_source::*;
pub(in crate::app) use sound_extract::*;
pub(in crate::app) use extract::*;

/// What a batch export over many tags managed.
pub(super) struct BatchExport {
    /// Files written, over every tag.
    pub(super) written: usize,
    /// Tags that wrote something.
    pub(super) tags: usize,
    /// `"path: error"` for each tag that failed.
    pub(super) failures: Vec<String>,
}

/// Run `write` over `entries`, collecting what failed rather than stopping
/// at it. `write` returns how many files the tag produced.
pub(super) fn export_each<'e>(
    entries: impl IntoIterator<Item = &'e TagEntry>,
    mut write: impl FnMut(&TagEntry) -> anyhow::Result<usize>,
) -> BatchExport {
    let mut batch = BatchExport {
        written: 0,
        tags: 0,
        failures: Vec::new(),
    };
    for entry in entries {
        match write(entry) {
            Ok(count) => {
                batch.written += count;
                batch.tags += 1;
            }
            Err(error) => batch
                .failures
                .push(format!("{}: {error:#}", entry.display_path)),
        }
    }
    batch
}

impl BatchExport {
    /// The status line: an error when nothing was written (`all_failed` with
    /// the failures, or `none_found`), otherwise `message(written, tags)` and
    /// which tags failed. It used to report only how many had.
    pub(super) fn finish(
        self,
        none_found: &str,
        all_failed: &str,
        message: impl FnOnce(usize, usize) -> String,
    ) -> anyhow::Result<String> {
        if self.written == 0 && !self.failures.is_empty() {
            anyhow::bail!("{all_failed}: {}", self.failures.join("; "));
        }
        if self.written == 0 {
            anyhow::bail!("{none_found}");
        }
        let mut line = message(self.written, self.tags);
        if !self.failures.is_empty() {
            line.push_str(&failure_summary(&self.failures));
        }
        Ok(line)
    }
}

/// `"; 5 failed: a: …; b: …; c: …; and 2 more"` — enough to act on without
/// swamping a status line.
fn failure_summary(failures: &[String]) -> String {
    listed_summary("failed", failures)
}

/// `"; 5 {what}: a; b; c; and 2 more"`: the first few of `items`, for a status
/// line. Nothing when there are none.
pub(super) fn listed_summary(what: &str, items: &[String]) -> String {
    const SHOWN: usize = 3;
    if items.is_empty() {
        return String::new();
    }
    let mut summary = format!(
        "; {} {what}: {}",
        items.len(),
        items[..items.len().min(SHOWN)].join("; ")
    );
    if items.len() > SHOWN {
        let _ = write!(summary, "; and {} more", items.len() - SHOWN);
    }
    summary
}

pub(super) fn extract_raw_tag(
    source: &TagSource,
    entry: &TagEntry,
    output: &Path,
) -> anyhow::Result<String> {
    let tag = read_entry(source, entry)?;
    tag.write(output)?;
    Ok(format!("Extracted raw tag {}", output.display()))
}


pub(in crate::app) mod state;
pub(in crate::app) use state::*;

/// Export: the container dump and its confirmation, the extract target window,
/// and a sound extraction waiting to start.
pub(in crate::app) struct ExportFeature {
    /// The one bulk container extraction allowed to run at a time.
    pub(in crate::app) container_dump_job: Option<ContainerDumpJob>,
    /// Pending sound-extraction batch (decode + write), drained by the audio layer.
    pub(in crate::app) pending_sound_extract: Option<ExtractRequest>,
    pub(in crate::app) pending_string_tool_reload: Option<string_list_window::StringToolReload>,
}

/// What export can be asked to do.
pub(in crate::app) enum ExportCommand {
    StringTransfer {
        stamp: KitStamp,
        key: String,
        import: bool,
        language: Option<usize>,
        path: PathBuf,
        options: string_transfer::StringTransferOptions,
    },
    ToolStringTransfer {
        stamp: KitStamp,
        key: String,
        import: bool,
    },
    SaveStringTransferTags {
        stamp: KitStamp,
        key: String,
        all: bool,
    },
    /// Extract `scope` of the containers of `kit` into `output`. The source is
    /// resolved from `kit` itself; the handler brings that workspace forward
    /// so its progress bar is the one on screen, and drops the run if the
    /// workspace has closed.
    StartContainerDump {
        kit: KitId,
        output: PathBuf,
        scope: ContainerDumpScope,
    },
    /// Extract the geometry or animations of the tag at `key` for `target`'s
    /// tools, starting with the folder picker.
    Extract {
        kit: KitId,
        kind: ExtractKind,
        key: String,
        target: blam_tags::game::Game,
    },
    /// Extract a sound a field asked for, once it can start.
    QueueSoundExtract(ExtractRequest),
}

impl Baboon {
    pub(in crate::app) fn apply_export_command(&mut self, command: ExportCommand, ctx: &egui::Context) {
        match command {
            ExportCommand::StringTransfer { stamp, key, import, language, path, options } => {
                self.finish_string_transfer_options(stamp, &key, import, language, &path, options);
            }
            ExportCommand::ToolStringTransfer { stamp, key, import } => {
                self.start_tool_string_transfer(stamp, &key, import, ctx);
            }
            ExportCommand::SaveStringTransferTags { stamp, key, all } => {
                if let Some(index) = self.model.resolve_stamp(stamp) {
                    // The window is modeless, so its workspace may be behind
                    // another tab; focus it whole, or the next Ctrl+S lands
                    // in a game the user is not looking at.
                    self.focus_kit(index);
                    let keys = if all { self.model.kits[index].parsed_tags.iter().filter(|(_, doc)| doc.dirty.is_set()).map(|(key, _)| key.clone()).collect() } else { vec![key] };
                    for key in keys {
                        if let Err(error) = self.save_tag_by_key(&key) { self.model.status = error; break; }
                    }
                }
            }
            ExportCommand::StartContainerDump { kit, output, scope } => {
                if self.focus_navigation_kit(kit) {
                    self.start_container_dump(kit, output, &scope, &ctx.clone());
                }
            }
            ExportCommand::Extract { kit, kind, key, target } => {
                // The key names a tag in the workspace the window was opened
                // from; two workspaces of one game share keys, so it used to
                // extract the other workspace's tag if that one was active.
                if !self.focus_navigation_kit(kit) {
                    self.model.status = "The workspace this extraction was for is closed.".to_owned();
                    return;
                }
                match kind {
                    ExtractKind::Geometry => self.begin_extract_geometry(&key, target, &ctx.clone()),
                    ExtractKind::Animation => self.begin_extract_animation(&key, target, &ctx.clone()),
                }
            }
            ExportCommand::QueueSoundExtract(request) => self.export.pending_sound_extract = Some(request),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_notes_are_listed_not_just_counted() {
        let notes: Vec<String> = ["a collided", "b skipped"].iter().map(|note| (*note).to_owned()).collect();
        assert_eq!(listed_summary("note(s)", &notes), "; 2 note(s): a collided; b skipped");
        assert_eq!(listed_summary("note(s)", &[]), "");
    }

    fn batch(written: usize, failures: usize) -> BatchExport {
        BatchExport {
            written,
            tags: written,
            failures: (0..failures)
                .map(|index| format!("objects/t{index}.bitmap: no images"))
                .collect(),
        }
    }

    fn finish(batch: BatchExport) -> anyhow::Result<String> {
        batch.finish("none found", "all failed", |written, tags| {
            format!("Wrote {written} from {tags}")
        })
    }

    /// A partly failed export says which tags failed, not only how many.
    #[test]
    fn a_batch_export_names_what_failed() {
        assert_eq!(finish(batch(4, 0)).unwrap(), "Wrote 4 from 4");
        assert_eq!(
            finish(batch(4, 2)).unwrap(),
            "Wrote 4 from 4; 2 failed: objects/t0.bitmap: no images; \
             objects/t1.bitmap: no images"
        );
        let many = finish(batch(1, 5)).unwrap();
        assert!(many.contains("objects/t2.bitmap") && !many.contains("objects/t3.bitmap"));
        assert!(many.ends_with("; and 2 more"), "{many}");

        let all = finish(batch(0, 2)).unwrap_err().to_string();
        assert!(all.starts_with("all failed: objects/t0.bitmap"), "{all}");
        assert_eq!(finish(batch(0, 0)).unwrap_err().to_string(), "none found");
    }
}
