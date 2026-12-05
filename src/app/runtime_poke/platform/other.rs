//! Every other platform: runtime poking is refused.

use super::*;

pub(super) fn clear_runtime_cache() {}

pub(super) fn prepare(
    _source: &TagSource,
    _entries: &[TagEntry],
    _entry: &TagEntry,
    _edited_bytes: &[u8],
    _prior: Option<&LastPoke>,
) -> Result<PokePlan, String> {
    Err("Runtime poking is only available on Windows".to_owned())
}

pub(super) fn execute(_plan: PokePlan) -> Result<(LastPoke, PokeReport), String> {
    Err("Runtime poking is only available on Windows".to_owned())
}

pub(super) fn undo(_last: &LastPoke) -> Result<PokeReport, String> {
    Err("Runtime poking is only available on Windows".to_owned())
}
