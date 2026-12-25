//! Bulk extraction of a Campaign Evolved container set's shipped tags to disk.
//! It owns export transformation and file-output preparation; interactive UI and document lifecycle management belong elsewhere.

use super::*;

use std::sync::atomic::AtomicUsize;

use anyhow::Context as _;

/// What a finished (or cancelled) bulk extraction actually did.
///
/// Every count is reported rather than folded into a pass/fail, because the
/// interesting answer is usually the one in the middle: a run that wrote most of
/// the game and skipped a hundred mod-only tags is a success, and saying only
/// "done" hides the hundred.
pub(in crate::app) struct ContainerDumpReport {
    pub(in crate::app) written: usize,
    /// Tags no shipped pack carries — a mod added them, so there is no game copy
    /// to extract.
    pub(in crate::app) skipped: usize,
    pub(in crate::app) failed: usize,
    pub(in crate::app) bytes: u64,
    pub(in crate::app) cancelled: bool,
    /// The first few failures, in full. The rest are only counted: a report that
    /// lists forty thousand broken tags is a report nobody reads.
    pub(in crate::app) failures: Vec<String>,
}

/// How many individual failures the report quotes before it just counts them.
const REPORTED_FAILURES: usize = 20;

#[derive(Default)]
struct DumpFailures {
    count: usize,
    examples: Vec<String>,
}

impl DumpFailures {
    fn record(&mut self, describe: impl FnOnce() -> String) {
        self.count += 1;
        if self.examples.len() < REPORTED_FAILURES {
            self.examples.push(describe());
        }
    }

    fn merge(&mut self, other: Self) {
        self.count += other.count;
        let remaining = REPORTED_FAILURES - self.examples.len();
        self.examples.extend(other.examples.into_iter().take(remaining));
    }
}

/// Write every tag the game's own packs ship into `output`, laid out like an
/// editing kit.
///
/// Deliberately reads the *shipped* payload rather than what [`read_entry`]
/// would load: a mod mounted over the game answers "what does the game run?",
/// and this question is "what does the game ship?". Tags only a mod provides
/// have no shipped copy and are counted as skipped rather than failed.
///
/// The `.ubulk` payload is already a byte-complete self-describing tag, so the
/// bytes go to disk untouched — no parse, no re-serialize, and nothing that
/// could lose a field Baboon does not model.
pub(in crate::app) fn dump_shipped_container_tags(
    source: &TagSource,
    entries: &[TagEntry],
    output: &Path,
    cancel: &AtomicBool,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> anyhow::Result<ContainerDumpReport> {
    let targets: Vec<&TagEntry> = entries
        .iter()
        .filter(|entry| matches!(entry.location, TagEntryLocation::Container { .. }))
        .collect();
    let total = targets.len();
    if total == 0 {
        anyhow::bail!("this workspace has no container tags to extract");
    }
    fs::create_dir_all(output).with_context(|| format!("failed to create {}", output.display()))?;

    // Reads decompress a container chunk and writes hit the filesystem, so this
    // is worth spreading — but only so far. Past a handful of threads the disk
    // is the limit and they only contend, the same shape the level export
    // measured at four.
    let worker_count = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1)
        .clamp(1, 8)
        .min(total);
    let chunk_size = total.div_ceil(worker_count).max(1);

    let done = AtomicUsize::new(0);
    let written = AtomicUsize::new(0);
    let skipped = AtomicUsize::new(0);
    let bytes = AtomicU64::new(0);

    progress(0, total);

    let failures = std::thread::scope(|scope| {
        let handles: Vec<_> = targets
            .chunks(chunk_size)
            .map(|chunk| {
                let (done, written, skipped, bytes) = (&done, &written, &skipped, &bytes);
                scope.spawn(move || {
                    let mut failures = DumpFailures::default();
                    for entry in chunk {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        match catching_panics(|| write_shipped_entry(source, entry, output)) {
                            Ok(Some(size)) => {
                                written.fetch_add(1, Ordering::Relaxed);
                                bytes.fetch_add(size, Ordering::Relaxed);
                            }
                            Ok(None) => {
                                skipped.fetch_add(1, Ordering::Relaxed);
                            }
                            Err(error) => failures.record(|| format!("{}: {error}", entry.display_path)),
                        }
                        // One message per tag would be tens of thousands of
                        // repaints for a bar that moves less than a pixel.
                        let now = done.fetch_add(1, Ordering::Relaxed) + 1;
                        if now == total || now % 256 == 0 {
                            progress(now, total);
                        }
                    }
                    failures
                })
            })
            .collect();
        // Each tag's panic is caught where it is written, so a join error is
        // a crash outside one; it is still a failure, never a silent loss.
        let mut failures = DumpFailures::default();
        for handle in handles {
            match handle.join() {
                Ok(worker_failures) => failures.merge(worker_failures),
                Err(panic) => failures.record(|| {
                    format!(
                        "an extraction worker crashed: {}",
                        blam_render::main::load_pool::panic_detail(panic.as_ref())
                    )
                }),
            }
        }
        failures
    });

    let cancelled = cancel.load(Ordering::Relaxed);
    let written = written.load(Ordering::Relaxed);
    let skipped = skipped.load(Ordering::Relaxed);
    let failed = failures.count;
    progress(done.load(Ordering::Relaxed), total);

    // Only a run that got nowhere is an error. A partial one has files on disk
    // and a tally worth reading, and reporting that as a failure would throw
    // both away.
    if written == 0 && failed > 0 {
        anyhow::bail!(
            "failed to extract any tag: {}",
            failures.examples[..failures.examples.len().min(3)].join("; ")
        );
    }

    Ok(ContainerDumpReport {
        written,
        skipped,
        failed,
        bytes: bytes.load(Ordering::Relaxed),
        cancelled,
        failures: failures.examples,
    })
}

/// Run one tag's write, a panic in it (a bad memory-mapped `.ucas` read)
/// turned into that tag's failure, so the rest of its worker's share is still
/// written and counted.
fn catching_panics(write: impl FnOnce() -> anyhow::Result<Option<u64>>) -> anyhow::Result<Option<u64>> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(write)).unwrap_or_else(|panic| {
        Err(anyhow::anyhow!(
            "reading it crashed: {}",
            blam_render::main::load_pool::panic_detail(panic.as_ref())
        ))
    })
}

/// `Ok(None)` when no shipped pack carries this tag; otherwise the byte count.
fn write_shipped_entry(
    source: &TagSource,
    entry: &TagEntry,
    output: &Path,
) -> anyhow::Result<Option<u64>> {
    let Some(bytes) = crate::core::source::read_shipped_entry_bytes(source, entry)? else {
        return Ok(None);
    };
    // Display paths come from container entries, never from a filesystem. A
    // group with no friendly name falls back to its space-padded FOURCC, and a
    // `..` joined onto the user's folder would write outside it; the engine's one
    // rule takes the first as Windows writes it and refuses the second.
    let relative = contained_path(&entry.display_path)
        .map_err(|refused| anyhow::anyhow!("no usable file name: {refused}"))?;
    let path = output.join(relative);
    // A whole install is tens of thousands of files, too many to wait for the
    // disk after each, and they can be extracted again.
    crate::core::fs_atomic::write_atomic_unsynced(&path, &bytes)
        .with_context(|| format!("failed to write {}", path.display()))?;
    Ok(Some(bytes.len() as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_examples_are_bounded_without_losing_counts_or_order() {
        let mut first = DumpFailures::default();
        let mut second = DumpFailures::default();
        first.record(|| "first".to_owned());
        for index in 0..REPORTED_FAILURES {
            second.record(|| format!("second {index}"));
        }
        second.record(|| panic!("no need to format another example"));
        first.merge(second);

        assert_eq!(first.count, REPORTED_FAILURES + 2);
        assert_eq!(first.examples.len(), REPORTED_FAILURES);
        assert_eq!(first.examples[0], "first");
        assert_eq!(first.examples[1], "second 0");
        assert_eq!(first.examples.last().unwrap(), &format!("second {}", REPORTED_FAILURES - 2));
    }

    /// A tag whose read panics is one failure with the panic in it, and the
    /// writes after it in the same worker still run.
    #[test]
    fn a_tag_whose_read_panics_is_counted_as_failed() {
        let crashed = catching_panics(|| panic!("ucas read out of range"));
        let message = format!("{:#}", crashed.unwrap_err());
        assert!(message.contains("ucas read out of range"), "{message}");
        assert_eq!(catching_panics(|| Ok(Some(4))).unwrap(), Some(4));
    }

    /// Tests against a Campaign Evolved install's containers; each skips
    /// without one.
    mod ce_paks {
        use super::*;
        use crate::core::test_kits::mount_ce_paks;

        /// Bulk extraction writes the *shipped* payload to a mirror of the browser
        /// tree.
        ///
        /// Run over a slice of the install rather than all of it: the layout, the
        /// choice of payload, and the skip accounting are what can be wrong, and none of
        /// them need forty thousand tags to show it.
        #[test]
        fn extracting_container_tags_mirrors_the_tree_with_shipped_bytes() {
            let Some(loaded) = mount_ce_paks() else { return };
            let sample = loaded
                .entries
                .iter()
                .filter(|entry| matches!(entry.location, TagEntryLocation::Container { .. }))
                // Deliberately small. What can be wrong here is the layout, the choice
                // of payload, and the skip accounting, and none of them need volume to
                // show it — while a fixture that writes hundreds of files makes the
                // whole suite's disk busy, and the index tests share one SQLite file.
                .take(24)
                .cloned()
                .collect::<Vec<_>>();
            assert!(!sample.is_empty(), "the mount enumerated container tags");

            let output = crate::core::test_kits::unique_temp_path("dump");
            let _ = std::fs::remove_dir_all(&output);
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let report = crate::app::export::container_dump::dump_shipped_container_tags(
                &loaded.source,
                &sample,
                &output,
                &cancel,
                &|_, _| {},
            )
            .expect("extract sample");

            assert_eq!(
                report.written + report.skipped + report.failed,
                sample.len(),
                "every sampled tag is accounted for"
            );
            assert!(report.written > 0, "the sample produced files");
            assert!(!report.cancelled);
            // Failures are named rather than swallowed. Not asserted to be zero: a run
            // over the whole install turns up a handful of payloads the Oodle decoder
            // rejects, and the contract is that those are reported and the rest are
            // still written — not that the game decompresses perfectly.
            assert_eq!(
                report.failures.len(),
                report.failed.min(20),
                "every failure up to the report cap is named"
            );

            for entry in &sample {
                let path = output.join(&entry.display_path);
                let shipped = match crate::core::source::read_shipped_entry_bytes(&loaded.source, entry) {
                    Ok(shipped) => shipped,
                    // Unreadable here means unreadable for the extraction too, and it is
                    // already counted in `failed`.
                    Err(_) => continue,
                };
                let Some(shipped) = shipped else {
                    // Mod-only: counted as skipped, and nothing written for it.
                    assert!(!path.exists(), "{} is mod-only", entry.display_path);
                    continue;
                };
                // `display_path` is the browser's own path, so joining it onto the
                // output root is the whole layout claim.
                let written =
                    std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
                assert_eq!(
                    written, shipped,
                    "{} was extracted verbatim from the shipped pack",
                    entry.display_path
                );
            }
            let _ = std::fs::remove_dir_all(&output);
        }

        /// Cancelling stops the run and still reports what it managed, rather than
        /// failing outright — a partial extraction has files on disk worth naming.
        #[test]
        fn a_cancelled_extraction_reports_what_it_wrote() {
            let Some(loaded) = mount_ce_paks() else { return };
            let sample = loaded
                .entries
                .iter()
                .filter(|entry| matches!(entry.location, TagEntryLocation::Container { .. }))
                .take(24)
                .cloned()
                .collect::<Vec<_>>();
            assert!(!sample.is_empty());
            let output = crate::core::test_kits::unique_temp_path("dump-cancel");
            let _ = std::fs::remove_dir_all(&output);
            // Already cancelled: every worker breaks on its first check, so nothing is
            // read and the run is still a reported outcome rather than an error.
            let cancel = std::sync::atomic::AtomicBool::new(true);
            let report = crate::app::export::container_dump::dump_shipped_container_tags(
                &loaded.source,
                &sample,
                &output,
                &cancel,
                &|_, _| {},
            )
            .expect("a cancelled run is not a failure");
            assert!(report.cancelled);
            assert_eq!(report.written, 0);
            assert_eq!(report.failed, 0);
            let _ = std::fs::remove_dir_all(&output);
        }
    }
}
