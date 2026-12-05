//! Applying, rolling back and undoing a poke's writes as one transaction.

use super::*;

pub(super) fn rollback<M: RuntimeWriteMemory + ?Sized>(
    memory: &M,
    completed: &[(u64, Vec<u8>)],
) -> Result<(), String> {
    let mut failures = Vec::new();
    for (address, bytes) in completed.iter().rev() {
        if let Err(error) = memory.write(*address, bytes) {
            failures.push(error);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

pub(super) fn apply_transaction<M: RuntimeWriteMemory + ?Sized>(
    memory: &M,
    patches: &[PokePatch],
) -> Result<(Vec<Vec<u8>>, PokeReport), String> {
    let mut originals = Vec::with_capacity(patches.len());
    for patch in patches {
        let live = memory.read(patch.address, patch.expected.len())?;
        if live != patch.expected && live != patch.edited {
            return Err(format!("live value conflict at {}", patch.field_path));
        }
        if !memory.is_writable(patch.address, patch.edited.len())? {
            return Err(format!(
                "destination is not writable at {}",
                patch.field_path
            ));
        }
        originals.push(live);
    }

    let mut completed: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut written_fields = 0usize;
    let mut written_bytes = 0usize;
    let mut skipped_fields = 0usize;
    for (index, patch) in patches.iter().enumerate() {
        let current = match memory.read(patch.address, patch.expected.len()) {
            Ok(bytes) => bytes,
            Err(error) => {
                return match rollback(memory, &completed) {
                    Ok(()) => Err(format!(
                        "poke pre-write check failed at {}: {error}; completed writes were rolled back",
                        patch.field_path
                    )),
                    Err(rollback_error) => Err(format!(
                        "poke pre-write check failed at {}: {error}; rollback also failed: {rollback_error}",
                        patch.field_path
                    )),
                };
            }
        };
        if current != patch.expected && current != patch.edited {
            return match rollback(memory, &completed) {
                Ok(()) => Err(format!(
                    "live value changed during poke at {}; completed writes were rolled back",
                    patch.field_path
                )),
                Err(rollback_error) => Err(format!(
                    "live value changed during poke at {}; rollback also failed: {rollback_error}",
                    patch.field_path
                )),
            };
        }
        originals[index] = current;
        if originals[index] == patch.edited {
            skipped_fields += 1;
            continue;
        }
        let attempt = memory.write(patch.address, &patch.edited).and_then(|()| {
            let verified = memory.read(patch.address, patch.edited.len())?;
            (verified == patch.edited)
                .then_some(())
                .ok_or_else(|| "write verification failed".to_owned())
        });
        if let Err(error) = attempt {
            let current_restore = memory.write(patch.address, &originals[index]);
            return match rollback(memory, &completed) {
                Ok(()) if current_restore.is_ok() => Err(format!(
                    "poke failed at {}: {error}; all attempted writes were rolled back",
                    patch.field_path
                )),
                Err(rollback_error) => Err(format!(
                    "poke failed at {}: {error}; rollback also failed: {rollback_error}",
                    patch.field_path
                )),
                Ok(()) => Err(format!(
                    "poke failed at {}: {error}; the failing write could not be restored: {}",
                    patch.field_path,
                    current_restore.unwrap_err()
                )),
            };
        }
        completed.push((patch.address, originals[index].clone()));
        written_fields += 1;
        written_bytes += patch.edited.len();
    }
    Ok((
        originals,
        PokeReport {
            written_fields,
            written_bytes,
            skipped_fields,
            message: "Poke complete".to_owned(),
        },
    ))
}

pub(super) fn undo_transaction<M: RuntimeWriteMemory + ?Sized>(
    memory: &M,
    patches: &[PokePatch],
    originals: &[Vec<u8>],
) -> Result<PokeReport, String> {
    if patches.len() != originals.len() {
        return Err("undo record is inconsistent".to_owned());
    }
    for patch in patches {
        let live = memory.read(patch.address, patch.edited.len())?;
        if live != patch.edited {
            return Err(format!(
                "cannot undo because live memory changed at {}",
                patch.field_path
            ));
        }
    }
    let mut completed: Vec<(u64, Vec<u8>)> = Vec::new();
    for (index, patch) in patches.iter().enumerate() {
        let original = &originals[index];
        if original == &patch.edited {
            continue;
        }
        let current = match memory.read(patch.address, patch.edited.len()) {
            Ok(bytes) => bytes,
            Err(error) => {
                return match rollback(memory, &completed) {
                    Ok(()) => Err(format!(
                        "undo pre-write check failed at {}: {error}; restored bytes were re-applied",
                        patch.field_path
                    )),
                    Err(rollback_error) => Err(format!(
                        "undo pre-write check failed at {}: {error}; undo rollback also failed: {rollback_error}",
                        patch.field_path
                    )),
                };
            }
        };
        if current != patch.edited {
            return match rollback(memory, &completed) {
                Ok(()) => Err(format!(
                    "live memory changed during undo at {}; restored bytes were re-applied",
                    patch.field_path
                )),
                Err(rollback_error) => Err(format!(
                    "live memory changed during undo at {}; undo rollback also failed: {rollback_error}",
                    patch.field_path
                )),
            };
        }
        let attempt = memory.write(patch.address, original).and_then(|()| {
            let verified = memory.read(patch.address, original.len())?;
            (verified == *original)
                .then_some(())
                .ok_or_else(|| "undo verification failed".to_owned())
        });
        if let Err(error) = attempt {
            let current_restore = memory.write(patch.address, &patch.edited);
            return match rollback(memory, &completed) {
                Ok(()) if current_restore.is_ok() => Err(format!(
                    "undo failed at {}: {error}; already-restored bytes were re-applied",
                    patch.field_path
                )),
                Err(rollback_error) => Err(format!(
                    "undo failed at {}: {error}; undo rollback also failed: {rollback_error}",
                    patch.field_path
                )),
                Ok(()) => Err(format!(
                    "undo failed at {}: {error}; the failing restore could not be re-applied: {}",
                    patch.field_path,
                    current_restore.unwrap_err()
                )),
            };
        }
        completed.push((patch.address, patch.edited.clone()));
    }
    Ok(PokeReport {
        written_fields: completed.len(),
        written_bytes: completed.iter().map(|(_, bytes)| bytes.len()).sum(),
        skipped_fields: patches.len() - completed.len(),
        message: "Undo complete".to_owned(),
    })
}
