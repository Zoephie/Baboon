//! The runtime tag index and string-id index read from the game's memory.

use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RuntimeIdentity {
    pub(super) process_id: u32,
    pub(super) creation_time: u64,
    pub(super) module_base: u64,
    pub(super) tag_table: u64,
}

#[derive(Clone, Debug)]
pub(super) struct RuntimeTag {
    pub(super) path: String,
    pub(super) group_tag: u32,
    pub(super) handle: u32,
    pub(super) entry_address: u64,
    pub(super) name_pointer: u64,
    pub(super) root_descriptor: u64,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct RuntimeTagIndex {
    pub(super) identity: RuntimeIdentity,
    pub(super) tags: Vec<RuntimeTag>,
    /// Positions in `tags` by group and normalized path, built once with the
    /// index: a lookup used to normalize every live tag's path each time.
    /// The index is rebuilt whole for each runtime identity, so this never
    /// goes stale on its own.
    pub(super) by_path: HashMap<(u32, String), Vec<usize>>,
}

#[derive(Clone, Debug)]
pub(super) struct RuntimeStringIdIndex {
    pub(super) by_name: HashMap<Vec<u8>, u32>,
    /// The registry state this index was read from; `None` for an index not
    /// read from a running game.
    pub(super) registry: Option<StringIdRegistry>,
}

/// Where the game's string-id registry lives and how full it is. The registry
/// only grows while a level is loaded, and is rebuilt (new allocations, or a
/// count that starts again) when it is torn down. An index read at one state
/// is reused while the state is the same, and a plan whose values came from
/// one state is refused once the state has moved: an id may now mean another
/// name.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) struct StringIdRegistry {
    pub(super) table_address: u64,
    pub(super) storage_address: u64,
    pub(super) strings_address: u64,
    pub(super) count: usize,
    pub(super) storage_used: usize,
}

impl RuntimeStringIdIndex {
    pub(super) fn resolve(&self, name: &str) -> Result<u32, String> {
        let Some(normalized) = normalize_string_id_name(name)? else {
            // An empty name is the null id, 0xFFFFFFFF, unless the running
            // game registered the empty string under an id of its own: the
            // registry parser accepts that name, and then the live encoding
            // of an empty string id is that id, so writing the null value
            // would neither clear a label nor match a shipped empty one.
            return Ok(self.by_name.get(b"".as_slice()).copied().unwrap_or(u32::MAX));
        };
        self.by_name.get(&normalized).copied().ok_or_else(|| {
            let normalized = String::from_utf8_lossy(&normalized);
            format!(
                "'{normalized}' is not registered in the running game; it cannot be poked (restart into a build that loads it)"
            )
        })
    }
}

impl RuntimeTagIndex {
    pub(super) fn new(identity: RuntimeIdentity, tags: Vec<RuntimeTag>) -> Self {
        let mut by_path: HashMap<(u32, String), Vec<usize>> = HashMap::with_capacity(tags.len());
        for (position, tag) in tags.iter().enumerate() {
            by_path
                .entry((tag.group_tag, normalize_tag_path(&tag.path)))
                .or_default()
                .push(position);
        }
        Self {
            identity,
            tags,
            by_path,
        }
    }

    pub(super) fn find(&self, path: &str, group_tag: u32) -> Result<&RuntimeTag, String> {
        let path = normalize_tag_path(path);
        let positions = self
            .by_path
            .get(&(group_tag, path))
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut matches = positions.iter().filter_map(|&position| self.tags.get(position));
        let first = matches
            .next()
            .ok_or_else(|| "tag is not loaded".to_owned())?;
        if matches.next().is_some() {
            let path = normalize_tag_path(&first.path);
            return Err(format!(
                "runtime tag lookup is ambiguous for {} ({})",
                path,
                format_group_tag(group_tag)
            ));
        }
        Ok(first)
    }
}

/// The page-aligned span to read every tag name from in one go: from the
/// lowest name pointer to `MAX_RUNTIME_NAME` past the highest, but never past
/// `limit`, the end of the committed region that holds the highest pointer.
pub(super) fn runtime_name_pool_bounds(pointers: &[u64], limit: u64) -> Result<Option<(u64, usize)>, String> {
    let Some(minimum) = pointers.iter().copied().min() else {
        return Ok(None);
    };
    let maximum = pointers.iter().copied().max().unwrap();
    if minimum == 0 {
        return Ok(None);
    }
    let start = minimum & !(RUNTIME_PAGE_SIZE - 1);
    let end = checked_add(maximum, MAX_RUNTIME_NAME as u64)?
        .checked_add(RUNTIME_PAGE_SIZE - 1)
        .ok_or_else(|| "runtime pointer arithmetic overflow".to_owned())?
        & !(RUNTIME_PAGE_SIZE - 1);
    let end = end.min(limit);
    let length = usize::try_from(
        end.checked_sub(start)
            .ok_or_else(|| "runtime pointer arithmetic overflow".to_owned())?,
    )
    .map_err(|_| "runtime name pool is too large".to_owned())?;
    Ok((length <= MAX_RUNTIME_NAME_POOL_SPAN).then_some((start, length)))
}

pub(super) fn runtime_name_from_pool(pool_start: u64, pool: &[u8], pointer: u64) -> Result<String, String> {
    let offset = usize::try_from(
        pointer
            .checked_sub(pool_start)
            .ok_or_else(|| "runtime tag name pointer is outside the name pool".to_owned())?,
    )
    .map_err(|_| "runtime tag name pointer is outside the name pool".to_owned())?;
    let tail = pool
        .get(offset..)
        .ok_or_else(|| "runtime tag name pointer is outside the name pool".to_owned())?;
    let end = tail
        .iter()
        .take(MAX_RUNTIME_NAME)
        .position(|byte| *byte == 0)
        .ok_or_else(|| "runtime tag name is not terminated".to_owned())?;
    std::str::from_utf8(&tail[..end])
        .map(str::to_owned)
        .map_err(|_| "runtime tag name is not UTF-8".to_owned())
}

pub(super) fn normalize_string_id_bytes(name: &[u8]) -> Result<Option<Vec<u8>>, String> {
    if name.is_empty() {
        return Ok(None);
    }
    if name.len() > STRING_ID_MAX_NAME_BYTES {
        return Err(format!(
            "string id name is longer than {STRING_ID_MAX_NAME_BYTES} bytes"
        ));
    }
    let mut bytes = name.to_vec();
    for byte in &mut bytes {
        *byte = match *byte {
            b'A'..=b'Z' => *byte + (b'a' - b'A'),
            b' ' | b'-' => b'_',
            byte => byte,
        };
    }
    Ok(Some(bytes))
}

pub(super) fn normalize_string_id_name(name: &str) -> Result<Option<Vec<u8>>, String> {
    normalize_string_id_bytes(name.as_bytes())
}

pub(super) fn string_id_storage_name(storage: &[u8], offset: u32) -> Result<&[u8], String> {
    let offset =
        usize::try_from(offset).map_err(|_| "string id storage offset overflow".to_owned())?;
    let tail = storage
        .get(offset..)
        .ok_or_else(|| "string id storage offset is outside the name blob".to_owned())?;
    let length = tail
        .iter()
        .take(STRING_ID_MAX_NAME_BYTES + 1)
        .position(|byte| *byte == 0)
        .ok_or_else(|| "runtime string id name is not terminated within 128 bytes".to_owned())?;
    Ok(&tail[..length])
}

pub(super) fn parse_runtime_string_id_table(
    table_address: u64,
    table: &[u8],
    storage: &[u8],
    expected_count: usize,
) -> Result<RuntimeStringIdIndex, String> {
    if table.len() < STRING_ID_TABLE_HEADER_SIZE {
        return Err("runtime string id mapping table header is truncated".to_owned());
    }
    let bucket_count = u32::from_le_bytes(table[0..4].try_into().unwrap()) as usize;
    let max_entries = u32::from_le_bytes(table[4..8].try_into().unwrap()) as usize;
    let value_size = u64::from_le_bytes(table[8..16].try_into().unwrap()) as usize;
    if bucket_count != STRING_ID_BUCKET_COUNT
        || max_entries != STRING_ID_MAX_ENTRIES
        || value_size != STRING_ID_VALUE_SIZE
    {
        return Err("unsupported runtime string id mapping-table layout".to_owned());
    }
    if expected_count == 0 {
        return Err("runtime string id registry is not initialized".to_owned());
    }
    if expected_count > max_entries {
        return Err("runtime string id count exceeds the mapping-table capacity".to_owned());
    }
    let buckets_size = bucket_count
        .checked_mul(8)
        .ok_or_else(|| "runtime string id table size overflow".to_owned())?;
    let nodes_start = STRING_ID_TABLE_HEADER_SIZE
        .checked_add(buckets_size)
        .ok_or_else(|| "runtime string id table size overflow".to_owned())?;
    let allocation_size = nodes_start
        .checked_add(
            max_entries
                .checked_mul(STRING_ID_NODE_SIZE)
                .ok_or_else(|| "runtime string id table size overflow".to_owned())?,
        )
        .ok_or_else(|| "runtime string id table size overflow".to_owned())?;
    if table.len() != allocation_size {
        return Err("runtime string id mapping-table allocation is truncated".to_owned());
    }

    let mut visited = HashSet::with_capacity(expected_count);
    let mut by_name = HashMap::with_capacity(expected_count);
    for bucket in 0..bucket_count {
        let bucket_offset = STRING_ID_TABLE_HEADER_SIZE + bucket * 8;
        let mut node_address =
            u64::from_le_bytes(table[bucket_offset..bucket_offset + 8].try_into().unwrap());
        while node_address != 0 {
            if visited.len() >= max_entries || !visited.insert(node_address) {
                return Err("runtime string id mapping table contains a corrupt chain".to_owned());
            }
            let node_offset = usize::try_from(
                node_address
                    .checked_sub(table_address)
                    .ok_or_else(|| "runtime string id node precedes its allocation".to_owned())?,
            )
            .map_err(|_| "runtime string id node offset overflow".to_owned())?;
            if node_offset < nodes_start
                || (node_offset - nodes_start) % STRING_ID_NODE_SIZE != 0
                || node_offset
                    .checked_add(STRING_ID_NODE_SIZE)
                    .is_none_or(|end| end > table.len())
            {
                return Err("runtime string id node is outside its allocation".to_owned());
            }
            let key = u64::from_le_bytes(table[node_offset..node_offset + 8].try_into().unwrap());
            let id = u32::try_from(key)
                .map_err(|_| "runtime string id mapping key exceeds 32 bits".to_owned())?;
            node_address = u64::from_le_bytes(
                table[node_offset + 0x10..node_offset + 0x18]
                    .try_into()
                    .unwrap(),
            );
            let storage_offset = u32::from_le_bytes(
                table[node_offset + 0x18..node_offset + 0x1c]
                    .try_into()
                    .unwrap(),
            );
            let name = string_id_storage_name(storage, storage_offset).map_err(|error| {
                let offset = storage_offset as usize;
                let preview = storage
                    .get(offset..offset.saturating_add(32).min(storage.len()))
                    .unwrap_or_default();
                format!(
                    "{error} for string id 0x{id:08X} at storage offset 0x{storage_offset:08X}: {preview:02X?}"
                )
            })?;
            let normalized = normalize_string_id_bytes(name)?.unwrap_or_default();
            if normalized != name {
                let name = String::from_utf8_lossy(name);
                return Err(format!(
                    "runtime string id registry contains an unnormalized name: {name}"
                ));
            }
            if let Some(previous) = by_name.insert(normalized.clone(), id)
                && previous != id
            {
                let normalized = String::from_utf8_lossy(&normalized);
                return Err(format!(
                    "runtime string id registry maps '{normalized}' to multiple ids"
                ));
            }
        }
    }
    if visited.len() != expected_count || by_name.len() != expected_count {
        return Err(format!(
            "runtime string id registry count mismatch: expected {expected_count}, found {}",
            by_name.len()
        ));
    }
    Ok(RuntimeStringIdIndex {
        by_name,
        registry: None,
    })
}
