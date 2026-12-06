//! Planning a poke: structure validation, patches, `Planner` and `compile_plan`.

use super::*;
use blam_tags::TagArray;

pub(super) const RUNTIME_CACHE_STALE: &str = "runtime address cache is stale";

/// The start of the error for a reference whose target is not in the index.
/// The target may have loaded after the cached index was built, so this asks
/// for one rediscovery too; the message and the check share this constant so
/// they cannot drift apart.
pub(super) const REFERENCED_TAG_NOT_LOADED: &str = "referenced tag is not loaded at";
pub(super) const UNCORROBORATED_REFERENCE_LAYOUT: &str =
    "no other tag reference in this tag confirms the live layout, so a blank reference cannot be filled at";

/// The engine's `s_tag_reference`, 16 bytes: group tag at `+0x0`, name
/// pointer at `+0x4`, name length at `+0x8` and tag index at `+0xc`. A blank
/// reference is `index == -1` alone; the name slots are bookkeeping that
/// poking neither reads nor writes. On disk the inline 16 bytes are a
/// placeholder (group and path live in a separate chunk), so this layout is
/// the only way to the live fields.
pub(super) const TAG_REFERENCE_SIZE: usize = 0x10;
pub(super) const TAG_REFERENCE_GROUP_OFFSET: u64 = 0x0;
pub(super) const TAG_REFERENCE_INDEX_OFFSET: u64 = 0xc;
pub(super) const NULL_TAG_INDEX: u32 = u32::MAX;

pub(super) fn should_refresh_runtime_index(error: &str) -> bool {
    error.starts_with(RUNTIME_CACHE_STALE)
        || error == "tag is not loaded"
        || error.starts_with(REFERENCED_TAG_NOT_LOADED)
}

pub(super) fn validate_runtime_tag_entry(memory: &dyn RuntimeMemory, tag: &RuntimeTag) -> Result<(), String> {
    let entry = memory
        .read(tag.entry_address, TAG_ENTRY_ROOT_OFFSET as usize)
        .map_err(|error| format!("{RUNTIME_CACHE_STALE}: {error}"))?;
    let salt = le_u16(&entry, 0);
    let group_offset = TAG_ENTRY_GROUP_OFFSET as usize;
    let name_offset = TAG_ENTRY_NAME_OFFSET as usize;
    let group_tag = le_u32(&entry, group_offset);
    let name_pointer = le_u64(&entry, name_offset);
    if (u32::from(salt) << 16) != tag.handle & 0xffff_0000
        || group_tag != tag.group_tag
        || name_pointer != tag.name_pointer
    {
        return Err(RUNTIME_CACHE_STALE.to_owned());
    }
    Ok(())
}

/// A tag's name as the game's memory or the browser spells it, as one
/// comparable tag path. The game names a tag by its Unreal package as often as
/// by its tag path, `/Game/Tags/Objects/...` or `\Game\Tags\Objects\...`, so
/// both separators are read here; what comes out is a tag path.
pub(super) fn normalize_tag_path(path: &str) -> String {
    let mut normalized = path
        .trim_matches('\0')
        .trim()
        .replace('/', "\\")
        .to_ascii_lowercase();
    while normalized.starts_with(tag_path::SEPARATOR) {
        normalized.remove(0);
    }
    loop {
        let mut stripped = false;
        for prefix in [r"meteorite\content\", r"content\", r"game\tags\", r"tags\"] {
            if let Some(rest) = normalized.strip_prefix(prefix) {
                normalized = rest.to_owned();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    tag_path::without_extension(&normalized).trim_matches(tag_path::SEPARATOR).to_owned()
}

pub(super) fn field_path(parent: &str, field: TagField<'_>) -> String {
    let name = field.display_name();
    let component = if name.is_empty() {
        format!("{}#{}", field.type_name(), field.ordinal())
    } else {
        format!("{}#{}", name, field.ordinal())
    };
    if parent.is_empty() {
        component
    } else {
        format!("{parent}/{component}")
    }
}

/// Every field's `(offset, length)` in `st`, in `fields_all` order. A field
/// runs to the next larger offset of any field, or to the struct's end. The
/// offsets are sorted once per struct so each field is a binary search, not a
/// scan of every other field.
pub(super) fn field_spans(st: TagStruct<'_>) -> Result<Vec<(usize, usize)>, String> {
    let size = st.size();
    let offsets: Vec<usize> = st
        .fields_all()
        .map(|field| field.definition().offset() as usize)
        .collect();
    let mut sorted = offsets.clone();
    sorted.sort_unstable();
    sorted.dedup();
    offsets
        .iter()
        .map(|&start| {
            if start > size {
                return Err(format!("schema offset is outside {}", st.name()));
            }
            let next = sorted.partition_point(|&offset| offset <= start);
            let end = sorted.get(next).copied().unwrap_or(size);
            if end > size {
                return Err(format!("schema field size is invalid in {}", st.name()));
            }
            Ok((start, end - start))
        })
        .collect()
}

pub(super) fn raw_span<'a>(st: TagStruct<'a>, start: usize, length: usize) -> Result<&'a [u8], String> {
    st.raw()
        .get(start..start.saturating_add(length))
        .ok_or_else(|| format!("tag data for {} is truncated", st.name()))
}

pub(super) fn probe_inline_scalars(
    memory: &dyn RuntimeMemory,
    baseline: TagStruct<'_>,
    live_address: u64,
    parent_path: &str,
    compared: &mut usize,
) -> Result<(), String> {
    let spans = field_spans(baseline)?;
    for (field, (offset, span)) in baseline.fields_all().zip(spans) {
        if *compared >= 2 {
            break;
        }
        let path = field_path(parent_path, field);
        let field_address = checked_add(live_address, offset as u64)?;
        match field.field_type() {
            TagFieldType::Struct => {
                if let Some(nested) = field.as_struct() {
                    probe_inline_scalars(memory, nested, field_address, &path, compared)?;
                }
            }
            TagFieldType::Array => {
                if let Some(array) = field.as_array() {
                    let element_size = array.definition().struct_definition().size();
                    for index in 0..array.len() {
                        if *compared >= 2 {
                            break;
                        }
                        let element_address = checked_index(field_address, index, element_size)?;
                        probe_inline_scalars(
                            memory,
                            array.element(index).unwrap(),
                            element_address,
                            &format!("{path}[{index}]"),
                            compared,
                        )?;
                    }
                }
            }
            TagFieldType::Block
            | TagFieldType::Data
            | TagFieldType::TagReference
            | TagFieldType::StringId
            | TagFieldType::OldStringId
            | TagFieldType::PageableResource
            | TagFieldType::ApiInterop
            | TagFieldType::VertexBuffer
            | TagFieldType::Pointer
            | TagFieldType::NonCacheRuntimeValue
            | TagFieldType::Custom
            | TagFieldType::Unknown
            | TagFieldType::Pad
            | TagFieldType::UselessPad
            | TagFieldType::Skip
            | TagFieldType::Explanation
            | TagFieldType::Terminator => {}
            _ => {
                let shipped = raw_span(baseline, offset, span)?;
                // Zeroed flags and pads lead many roots, and zeroed memory
                // matches them whatever it holds, so only a non-zero value
                // can tell this tag apart from some other allocation.
                if shipped.iter().all(|&byte| byte == 0) {
                    continue;
                }
                let live = memory.read(field_address, span)?;
                if live != shipped {
                    return Err(format!(
                        "live scalar probe does not match the shipped tag at {path}"
                    ));
                }
                *compared += 1;
            }
        }
    }
    Ok(())
}

/// Whether two fields read as the same value. Compared directly, without
/// formatting either side; only a value that does not equal itself (a NaN
/// float, whose bytes the callers have already compared) falls back to its
/// printed form, which treats two NaNs as the same.
pub(super) fn same_field_value(before: TagField<'_>, after: TagField<'_>) -> bool {
    let (before, after) = (before.value(), after.value());
    before == after || format!("{before:?}") == format!("{after:?}")
}

pub(super) fn string_id_text(field: TagField<'_>) -> Result<String, String> {
    match field.value() {
        Some(TagFieldData::StringId(value)) | Some(TagFieldData::OldStringId(value)) => {
            Ok(value.string)
        }
        _ => Err(format!(
            "missing string-id value at {}",
            field.display_name()
        )),
    }
}

pub(super) fn resources_equal(before: TagResource<'_>, after: TagResource<'_>) -> bool {
    std::mem::discriminant(&before.kind()) == std::mem::discriminant(&after.kind())
        && before.inline_bytes() == after.inline_bytes()
        && before.exploded_payload() == after.exploded_payload()
        && before.xsync_payload() == after.xsync_payload()
        && match (before.as_struct(), after.as_struct()) {
            (Some(before), Some(after)) => structs_equal(before, after),
            (None, None) => true,
            _ => false,
        }
}

pub(super) fn structs_equal(before: TagStruct<'_>, after: TagStruct<'_>) -> bool {
    if before.size() != after.size() || before.raw() != after.raw() {
        return false;
    }
    let before_fields: Vec<_> = before.fields_all().collect();
    let after_fields: Vec<_> = after.fields_all().collect();
    if before_fields.len() != after_fields.len() {
        return false;
    }
    before_fields.into_iter().zip(after_fields).all(
        |(before_field, after_field)| match before_field.field_type() {
            TagFieldType::Struct => match (before_field.as_struct(), after_field.as_struct()) {
                (Some(before), Some(after)) => structs_equal(before, after),
                (None, None) => true,
                _ => false,
            },
            TagFieldType::Array => match (before_field.as_array(), after_field.as_array()) {
                (Some(before), Some(after)) if before.len() == after.len() => (0..before.len())
                    .all(|index| {
                        structs_equal(
                            before.element(index).unwrap(),
                            after.element(index).unwrap(),
                        )
                    }),
                (None, None) => true,
                _ => false,
            },
            TagFieldType::Block => match (before_field.as_block(), after_field.as_block()) {
                (Some(before), Some(after)) if before.len() == after.len() => (0..before.len())
                    .all(|index| {
                        structs_equal(
                            before.element(index).unwrap(),
                            after.element(index).unwrap(),
                        )
                    }),
                (None, None) => true,
                _ => false,
            },
            TagFieldType::Data => before_field.as_data() == after_field.as_data(),
            TagFieldType::PageableResource => {
                match (before_field.as_resource(), after_field.as_resource()) {
                    (Some(before), Some(after)) => resources_equal(before, after),
                    (None, None) => true,
                    _ => false,
                }
            }
            _ => same_field_value(before_field, after_field),
        },
    )
}

pub(super) fn unique_permutation_reordered(before: &[u64], after: &[u64]) -> bool {
    if before.len() != after.len() || before == after {
        return false;
    }
    let before_unique: HashSet<u64> = before.iter().copied().collect();
    let after_unique: HashSet<u64> = after.iter().copied().collect();
    before_unique.len() == before.len()
        && after_unique.len() == after.len()
        && before_unique == after_unique
}

/// The shipped and edited struct's fields, paired, once their layouts are
/// shown to match: the same size, the same number of fields, and each pair
/// of one type at one offset. The structure check and the planner both walk
/// pairs from here, so they cannot disagree about what a matching layout is.
fn paired_fields<'a, 'b>(
    baseline: TagStruct<'a>,
    edited: TagStruct<'b>,
    parent_path: &str,
) -> Result<Vec<(TagField<'a>, TagField<'b>)>, String> {
    if baseline.size() != edited.size() {
        return Err(format!("structural edit cannot be poked at {parent_path}"));
    }
    let baseline_fields: Vec<_> = baseline.fields_all().collect();
    let edited_fields: Vec<_> = edited.fields_all().collect();
    if baseline_fields.len() != edited_fields.len() {
        return Err(format!("schema mismatch at {parent_path}"));
    }
    let pairs: Vec<_> = baseline_fields.into_iter().zip(edited_fields).collect();
    if pairs.iter().any(|(before_field, after_field)| {
        before_field.field_type() != after_field.field_type()
            || before_field.definition().offset() != after_field.definition().offset()
    }) {
        return Err(format!("schema mismatch at {parent_path}"));
    }
    Ok(pairs)
}

/// The structure check that runs before anything is read from the game:
/// every pair of fields matches, fixed arrays and blocks keep their counts,
/// and no block was reordered. The same walk the planner takes
/// ([`walk_pairs`]), with nothing read and nothing planned.
pub(super) fn validate_poke_structure(
    baseline: TagStruct<'_>,
    edited: TagStruct<'_>,
    parent_path: &str,
) -> Result<(), String> {
    walk_pairs(&mut StructureCheck, baseline, edited, (), parent_path)
}

/// A walk over a shipped struct and its edited copy, pair of fields by pair
/// of fields. The structure check, which only looks, and the planner, which
/// reads the live tag and plans writes, differ only in where a pair lives
/// and in what they do at a block and at a leaf field; [`walk_pairs`] is the
/// descent through structs, fixed arrays and blocks they share.
pub(super) trait PairedWalk {
    /// Where a struct of the pair lives: its live address to the planner,
    /// nothing to the check.
    type At: Copy;
    /// Each field's offset and span in `baseline`, in field order.
    fn spans(&self, baseline: TagStruct<'_>) -> Result<Vec<(usize, usize)>, String>;
    /// Where the field at `offset` of a struct at `at` lives.
    fn field(&self, at: Self::At, offset: usize) -> Result<Self::At, String>;
    /// Where element `index`, `size` bytes each, of elements at `base` lives.
    fn element(&self, base: Self::At, index: usize, size: usize) -> Result<Self::At, String>;
    /// The size of a fixed array pair's elements, once it is shown to
    /// match. Called with the counts already equal.
    fn array_element_size(&self, before: TagArray<'_>, after: TagArray<'_>, path: &str) -> Result<usize, String>;
    /// A block pair of `len` elements each, whose descriptor is at
    /// `descriptor`: where its elements start and their size, or `None`
    /// when there are none to walk.
    fn block<'a, 'b>(
        &mut self,
        before: Option<TagBlock<'a>>,
        after: Option<TagBlock<'b>>,
        len: usize,
        descriptor: Self::At,
        path: &str,
    ) -> Result<Option<PairedBlock<'a, 'b, Self::At>>, String>;
    /// Any pair that is not a struct, fixed array or block.
    fn leaf(&mut self, leaf: PairedLeaf<'_, '_>, at: Self::At, path: &str) -> Result<(), String>;
}

/// A block pair whose elements [`walk_pairs`] goes on into.
pub(super) struct PairedBlock<'a, 'b, At> {
    pub(super) before: TagBlock<'a>,
    pub(super) after: TagBlock<'b>,
    pub(super) base: At,
    pub(super) element_size: usize,
}

/// A leaf pair of fields, with the structs holding them and the shipped
/// field's offset and span there.
#[derive(Clone, Copy)]
pub(super) struct PairedLeaf<'a, 'b> {
    pub(super) baseline: TagStruct<'a>,
    pub(super) edited: TagStruct<'b>,
    pub(super) before: TagField<'a>,
    pub(super) after: TagField<'b>,
    pub(super) offset: usize,
    pub(super) span: usize,
}

/// Walk `baseline` and `edited`, at `at`, with `walk`: see [`PairedWalk`].
pub(super) fn walk_pairs<W: PairedWalk>(
    walk: &mut W,
    baseline: TagStruct<'_>,
    edited: TagStruct<'_>,
    at: W::At,
    parent_path: &str,
) -> Result<(), String> {
    let pairs = paired_fields(baseline, edited, parent_path)?;
    let spans = walk.spans(baseline)?;
    for ((before_field, after_field), (offset, span)) in pairs.into_iter().zip(spans) {
        let path = field_path(parent_path, before_field);
        let field_at = walk.field(at, offset)?;
        match before_field.field_type() {
            TagFieldType::Struct => {
                let before = before_field
                    .as_struct()
                    .ok_or_else(|| format!("missing shipped struct at {path}"))?;
                let after = after_field
                    .as_struct()
                    .ok_or_else(|| format!("missing edited struct at {path}"))?;
                walk_pairs(walk, before, after, field_at, &path)?;
            }
            TagFieldType::Array => {
                let before = before_field
                    .as_array()
                    .ok_or_else(|| format!("missing shipped fixed array at {path}"))?;
                let after = after_field
                    .as_array()
                    .ok_or_else(|| format!("missing edited fixed array at {path}"))?;
                if before.len() != after.len() {
                    return Err(format!("structural edit cannot be poked at {path}"));
                }
                let element_size = walk.array_element_size(before, after, &path)?;
                for index in 0..before.len() {
                    let before_element = before
                        .element(index)
                        .ok_or_else(|| format!("missing shipped array element at {path}[{index}]"))?;
                    let after_element = after
                        .element(index)
                        .ok_or_else(|| format!("missing edited array element at {path}[{index}]"))?;
                    let element_at = walk.element(field_at, index, element_size)?;
                    walk_pairs(walk, before_element, after_element, element_at, &format!("{path}[{index}]"))?;
                }
            }
            TagFieldType::Block => {
                let before = before_field.as_block();
                let after = after_field.as_block();
                let len = before.map_or(0, |block| block.len());
                if len != after.map_or(0, |block| block.len()) {
                    return Err(format!("structural edit cannot be poked at {path}"));
                }
                let Some(block) = walk.block(before, after, len, field_at, &path)? else {
                    continue;
                };
                for index in 0..len {
                    let element_at = walk.element(block.base, index, block.element_size)?;
                    walk_pairs(
                        walk,
                        block.before.element(index).unwrap(),
                        block.after.element(index).unwrap(),
                        element_at,
                        &format!("{path}[{index}]"),
                    )?;
                }
            }
            _ => walk.leaf(
                PairedLeaf { baseline, edited, before: before_field, after: after_field, offset, span },
                field_at,
                &path,
            )?,
        }
    }
    Ok(())
}

/// [`validate_poke_structure`]'s walk: nothing is read, and the only check
/// past the shared ones is that no block was reordered.
struct StructureCheck;

impl PairedWalk for StructureCheck {
    type At = ();

    fn spans(&self, baseline: TagStruct<'_>) -> Result<Vec<(usize, usize)>, String> {
        // Nothing here reads a span, so a malformed schema offset is left
        // for the planner to report.
        Ok(vec![(0, 0); baseline.fields_all().count()])
    }

    fn field(&self, (): (), _offset: usize) -> Result<(), String> {
        Ok(())
    }

    fn element(&self, (): (), _index: usize, _size: usize) -> Result<(), String> {
        Ok(())
    }

    fn array_element_size(&self, _before: TagArray<'_>, _after: TagArray<'_>, _path: &str) -> Result<usize, String> {
        Ok(0)
    }

    fn block<'a, 'b>(
        &mut self,
        before: Option<TagBlock<'a>>,
        after: Option<TagBlock<'b>>,
        len: usize,
        (): (),
        path: &str,
    ) -> Result<Option<PairedBlock<'a, 'b, ()>>, String> {
        let (Some(before), Some(after)) = (before, after) else {
            return Ok(None);
        };
        let before_full: Vec<u64> = (0..len).map(|index| element_fingerprint(before.element(index))).collect();
        let after_full: Vec<u64> = (0..len).map(|index| element_fingerprint(after.element(index))).collect();
        let before_shallow: Vec<u64> = (0..len).map(|index| shallow_fingerprint(before.element(index))).collect();
        let after_shallow: Vec<u64> = (0..len).map(|index| shallow_fingerprint(after.element(index))).collect();
        if unique_permutation_reordered(&before_full, &after_full)
            || unique_permutation_reordered(&before_shallow, &after_shallow)
        {
            return Err(format!("block reorder cannot be poked at {path}"));
        }
        Ok(Some(PairedBlock { before, after, base: (), element_size: 0 }))
    }

    fn leaf(&mut self, _leaf: PairedLeaf<'_, '_>, (): (), _path: &str) -> Result<(), String> {
        Ok(())
    }
}

/// A string id a poke changes: the field's live address and path, and its
/// shipped and edited text.
#[derive(Clone, Copy)]
pub(super) struct StringIdChange<'a> {
    pub(super) address: u64,
    pub(super) before: &'a str,
    pub(super) after: &'a str,
    pub(super) path: &'a str,
}

/// Reads the running game's string-id index on demand.
pub(super) type LoadStringIds<'a> = &'a dyn Fn() -> Result<Arc<RuntimeStringIdIndex>, String>;

/// The running game's string ids, read the first time a planned value needs
/// them. Reading the registry is tens of megabytes and can fail for reasons
/// that have nothing to do with a scalar or reference edit, so an edit that
/// writes no string id never pays for it or fails on it.
pub(super) struct LazyStringIds<'a> {
    pub(super) load: LoadStringIds<'a>,
    pub(super) loaded: Option<Arc<RuntimeStringIdIndex>>,
}

impl<'a> LazyStringIds<'a> {
    pub(super) fn new(load: LoadStringIds<'a>) -> Self {
        Self { load, loaded: None }
    }

    pub(super) fn get(&mut self) -> Result<Arc<RuntimeStringIdIndex>, String> {
        let index = match self.loaded.take() {
            Some(index) => index,
            None => (self.load)()?,
        };
        Ok(Arc::clone(self.loaded.insert(index)))
    }
}

pub(super) struct Planner<'a> {
    pub(super) memory: &'a dyn RuntimeMemory,
    pub(super) index: &'a RuntimeTagIndex,
    pub(super) string_ids: LazyStringIds<'a>,
    pub(super) prior: Option<&'a LastPoke>,
    pub(super) patches: Vec<PokePatch>,
    /// Every populated shipped reference the walk passed, for the survey
    /// that must corroborate the layout before a blank reference is filled.
    pub(super) surveyed_references: Vec<SurveyedReference>,
    /// Blank references the edit fills, planned after the walk.
    pub(super) deferred_fills: Vec<DeferredFill>,
    /// Every live tag a planned reference value resolved to.
    pub(super) reference_targets: Vec<RuntimeTag>,
    /// Whether any planned value is a string id.
    pub(super) writes_string_ids: bool,
}

impl<'a> Planner<'a> {
    /// An empty plan against `memory` and `index`, reading string ids
    /// through `string_ids` only if a value needs one, and trusting what
    /// `prior` (the last poke of this same tag) wrote.
    pub(super) fn new(
        memory: &'a dyn RuntimeMemory,
        index: &'a RuntimeTagIndex,
        string_ids: LoadStringIds<'a>,
        prior: Option<&'a LastPoke>,
    ) -> Self {
        Self {
            memory,
            index,
            string_ids: LazyStringIds::new(string_ids),
            prior,
            patches: Vec::new(),
            surveyed_references: Vec::new(),
            deferred_fills: Vec::new(),
            reference_targets: Vec::new(),
            writes_string_ids: false,
        }
    }
}

impl Planner<'_> {
    /// Plan writing `edited` over `expected` at `address`, if the live value
    /// allows it: the shipped value, the edited one already, or what the
    /// prior poke of this field wrote. A value equal to the shipped one is
    /// planned only to undo a prior poke.
    pub(super) fn patch(&mut self, address: u64, expected: &[u8], edited: &[u8], path: &str) -> Result<(), String> {
        let prior_patch = self.prior.and_then(|last| {
            last.plan.patches.iter().find(|patch| {
                patch.address == address
                    && patch.edited.len() == edited.len()
                    && patch.field_path == path
            })
        });
        if expected == edited && prior_patch.is_none() {
            return Ok(());
        }
        let live = self.memory.read(address, expected.len())?;
        let effective_expected = if live == expected || live == edited {
            expected
        } else if let Some(prior_patch) = prior_patch.filter(|patch| live == patch.edited) {
            prior_patch.edited.as_slice()
        } else {
            return Err(format!(
                "live value conflicts with the shipped tag at {path}"
            ));
        };
        if live == edited && expected == edited {
            return Ok(());
        }
        if !self.memory.is_writable(address, expected.len())? {
            return Err(format!("destination is not writable at {path}"));
        }
        self.patches.push(PokePatch {
            address,
            expected: effective_expected.to_vec(),
            edited: edited.to_vec(),
            field_path: path.to_owned(),
        });
        Ok(())
    }

    /// [`Self::patch`] for a string id: both names resolved to the ids the
    /// running game registered for them.
    pub(super) fn patch_string_id(
        &mut self,
        string_ids: &RuntimeStringIdIndex,
        change: StringIdChange<'_>,
    ) -> Result<(), String> {
        let StringIdChange { address, before, after, path } = change;
        let expected = string_ids
            .resolve(before)
            .map_err(|error| format!("shipped {error} at {path}"))?;
        let edited = string_ids
            .resolve(after)
            .map_err(|error| format!("{error} at {path}"))?;
        self.patch(address, &expected.to_le_bytes(), &edited.to_le_bytes(), path)
    }
}

/// A populated shipped reference: where it lives and what it names.
pub(super) struct SurveyedReference {
    pub(super) field_address: u64,
    pub(super) group_tag: u32,
    pub(super) name: String,
}

/// A blank reference the edit fills, waiting on the survey.
pub(super) struct DeferredFill {
    pub(super) field_address: u64,
    pub(super) group_tag: u32,
    pub(super) handle: u32,
    pub(super) path: String,
}

/// The previous poke's patch at `address` for this field, with the bytes it
/// found there, so a revert can be planned against the poked state.
pub(super) fn prior_patch_and_original<'p>(
    prior: Option<&'p LastPoke>,
    address: u64,
    path: &str,
) -> Option<(&'p PokePatch, &'p [u8])> {
    let last = prior?;
    last.plan
        .patches
        .iter()
        .zip(&last.originals)
        .find(|(patch, _)| {
            patch.address == address && patch.edited.len() == 4 && patch.field_path == path
        })
        .map(|(patch, original)| (patch, original.as_slice()))
}

impl PairedWalk for Planner<'_> {
    type At = u64;

    fn spans(&self, baseline: TagStruct<'_>) -> Result<Vec<(usize, usize)>, String> {
        field_spans(baseline)
    }

    fn field(&self, at: u64, offset: usize) -> Result<u64, String> {
        checked_add(at, offset as u64)
    }

    fn element(&self, base: u64, index: usize, size: usize) -> Result<u64, String> {
        checked_index(base, index, size)
    }

    fn array_element_size(&self, before: TagArray<'_>, after: TagArray<'_>, path: &str) -> Result<usize, String> {
        let element_size = before.definition().struct_definition().size();
        if element_size != after.definition().struct_definition().size() {
            return Err(format!("schema mismatch at {path}"));
        }
        Ok(element_size)
    }

    /// The live block at `descriptor_address` must hold the shipped count
    /// and point at readable data.
    fn block<'a, 'b>(
        &mut self,
        before: Option<TagBlock<'a>>,
        after: Option<TagBlock<'b>>,
        len: usize,
        descriptor_address: u64,
        path: &str,
    ) -> Result<Option<PairedBlock<'a, 'b, u64>>, String> {
        let descriptor = self.memory.read(descriptor_address, 12)?;
        let live_count = le_u32(&descriptor, 0) as usize;
        if live_count != len {
            return Err(format!("stale live block count at {path}"));
        }
        if len == 0 {
            return Ok(None);
        }
        let encoded_data = le_u32(&descriptor, 4);
        let encoded_definition = le_u32(&descriptor, 8);
        let data_address = self.memory.resolve_offset(encoded_data)?;
        let definition_address = self.memory.resolve_offset(encoded_definition)?;
        self.memory
            .read(definition_address, 1)
            .map_err(|_| format!("live block definition pointer is unreadable at {path}"))?;
        let before = before.unwrap();
        let after = after.unwrap();
        if before.element_size() != after.element_size() {
            return Err(format!("structural edit cannot be poked at {path}"));
        }
        let element_size = before.element_size();
        Ok(Some(PairedBlock { before, after, base: data_address, element_size }))
    }

    fn leaf(&mut self, leaf: PairedLeaf<'_, '_>, field_address: u64, path: &str) -> Result<(), String> {
        let PairedLeaf { baseline, edited, before: before_field, after: after_field, offset, span } = leaf;
        match before_field.field_type() {
            TagFieldType::Data => {
                self.plan_data(before_field, after_field, field_address, span, path)?;
            }
            TagFieldType::TagReference => {
                self.plan_reference(before_field, after_field, field_address, span, path)?;
            }
            TagFieldType::PageableResource => {
                let before = before_field.as_resource();
                let after = after_field.as_resource();
                let unchanged = match (before, after) {
                    (Some(before), Some(after)) => resources_equal(before, after),
                    (None, None) => true,
                    _ => false,
                };
                if !unchanged {
                    return Err(format!("pageable-resource edit cannot be poked at {path}"));
                }
            }
            TagFieldType::StringId | TagFieldType::OldStringId => {
                let before = string_id_text(before_field)?;
                let after = string_id_text(after_field)?;
                if before != after {
                    self.writes_string_ids = true;
                    let string_ids = self.string_ids.get()?;
                    self.patch_string_id(
                        &string_ids,
                        StringIdChange { address: field_address, before: &before, after: &after, path },
                    )?;
                } else if let Some((_, original)) = self.prior.and_then(|last| {
                    last.plan
                        .patches
                        .iter()
                        .enumerate()
                        .find(|(_, patch)| {
                            patch.address == field_address
                                && patch.field_path == path
                                && patch.edited.len() == 4
                        })
                        .and_then(|(index, patch)| {
                            last.originals.get(index).map(|original| (patch, original))
                        })
                }) {
                    self.writes_string_ids = true;
                    self.patch(
                        field_address,
                        original,
                        original,
                        path,
                    )?;
                }
            }
            TagFieldType::ApiInterop
            | TagFieldType::VertexBuffer
            | TagFieldType::Pointer
            | TagFieldType::NonCacheRuntimeValue
            | TagFieldType::Unknown => {
                let before = raw_span(baseline, offset, span)?;
                let after = raw_span(edited, offset, span)?;
                if before != after
                    || !same_field_value(before_field, after_field)
                {
                    return Err(format!("unverified field representation at {path}"));
                }
            }
            TagFieldType::Pad
            | TagFieldType::UselessPad
            | TagFieldType::Skip
            | TagFieldType::Explanation
            | TagFieldType::Custom
            | TagFieldType::Terminator => {}
            _ => {
                let before = raw_span(baseline, offset, span)?;
                let after = raw_span(edited, offset, span)?;
                if before == after
                    && !same_field_value(before_field, after_field)
                {
                    return Err(format!("unverified field representation at {path}"));
                }
                self.patch(
                    field_address,
                    before,
                    after,
                    path,
                )?;
            }
        }
        Ok(())
    }
}

impl Planner<'_> {
    /// Plan `edited` over `baseline`, a struct at `live_address`.
    pub(super) fn plan_struct(
        &mut self,
        baseline: TagStruct<'_>,
        edited: TagStruct<'_>,
        live_address: u64,
        parent_path: &str,
    ) -> Result<(), String> {
        walk_pairs(self, baseline, edited, live_address, parent_path)
    }

    pub(super) fn plan_data(
        &mut self,
        before_field: TagField<'_>,
        after_field: TagField<'_>,
        descriptor_address: u64,
        span: usize,
        path: &str,
    ) -> Result<(), String> {
        let before = before_field
            .as_data()
            .ok_or_else(|| format!("missing shipped data at {path}"))?;
        let after = after_field
            .as_data()
            .ok_or_else(|| format!("missing edited data at {path}"))?;
        if before.len() != after.len() {
            return Err(format!("resized data cannot be poked at {path}"));
        }
        if before.is_empty() {
            return if before == after {
                Ok(())
            } else {
                Err(format!("empty data cannot be replaced at {path}"))
            };
        }
        let descriptor = self.memory.read(descriptor_address, span)?;
        let length =
            u32::try_from(before.len()).map_err(|_| format!("data is too large at {path}"))?;
        if !descriptor
            .as_chunks::<4>().0.iter()
            .any(|chunk| u32::from_le_bytes(*chunk) == length)
        {
            return Err(format!("live data length was not found at {path}"));
        }
        let mut descriptor_addresses = Vec::new();
        let mut candidates = Vec::new();
        for chunk in descriptor.as_chunks::<4>().0.iter() {
            let encoded = u32::from_le_bytes(*chunk);
            let Ok(address) = self.memory.resolve_offset(encoded) else {
                continue;
            };
            descriptor_addresses.push(address);
            let Ok(live) = self.memory.read(address, before.len()) else {
                continue;
            };
            if live == before || live == after {
                candidates.push(address);
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        let trusted_prior = self.prior.and_then(|last| {
            let mut matches = last.plan.patches.iter().filter(|patch| {
                patch.field_path == path
                    && patch.edited.len() == before.len()
                    && descriptor_addresses.contains(&patch.address)
                    && self
                        .memory
                        .read(patch.address, patch.edited.len())
                        .is_ok_and(|live| live == patch.edited)
            });
            let first = matches.next();
            first.filter(|_| matches.next().is_none())
        });
        if let Some(prior_patch) = trusted_prior {
            candidates.clear();
            candidates.push(prior_patch.address);
        } else if before == after {
            return Ok(());
        }
        if candidates.len() != 1 {
            return Err(format!(
                "live data descriptor layout is not uniquely verified at {path}"
            ));
        }
        self.patch(
            candidates[0],
            before,
            after,
            path,
        )
    }

    pub(super) fn reference_handle(
        &mut self,
        reference: Option<&(u32, String)>,
        path: &str,
    ) -> Result<u32, String> {
        match reference {
            None => Ok(NULL_TAG_INDEX),
            Some((group, name)) => {
                let tag = self
                    .index
                    .find(name, *group)
                    .map_err(|_| format!("{REFERENCED_TAG_NOT_LOADED} {path}: {name}"))?;
                validate_runtime_tag_entry(self.memory, tag)?;
                let handle = tag.handle;
                if !self
                    .reference_targets
                    .iter()
                    .any(|known| known.entry_address == tag.entry_address && known.handle == handle)
                {
                    self.reference_targets.push(tag.clone());
                }
                Ok(handle)
            }
        }
    }

    /// Plans a tag reference by the engine's `s_tag_reference` layout: the
    /// index is written at `+0xc`, and the group at `+0x0` when the edit
    /// changes it. Placement is verified, never searched for: `Planner::patch`
    /// refuses unless `+0xc` already holds the handle the shipped target
    /// resolves to (or one a previous poke wrote there).
    pub(super) fn plan_reference(
        &mut self,
        before_field: TagField<'_>,
        after_field: TagField<'_>,
        field_address: u64,
        span: usize,
        path: &str,
    ) -> Result<(), String> {
        let before = match before_field.value() {
            Some(TagFieldData::TagReference(reference)) => reference.group_tag_and_name,
            _ => return Err(format!("missing shipped tag reference at {path}")),
        };
        let after = match after_field.value() {
            Some(TagFieldData::TagReference(reference)) => reference.group_tag_and_name,
            _ => return Err(format!("missing edited tag reference at {path}")),
        };
        if span != TAG_REFERENCE_SIZE {
            return Err(format!("unexpected tag-reference size at {path}"));
        }
        // Every populated shipped reference can vouch for the layout when a
        // blank one is filled later in the walk. Nothing is read here: the
        // survey only runs if a fill needs it, so an untouched reference never
        // costs a read or gates the plan.
        if let Some((group_tag, name)) = &before {
            self.surveyed_references.push(SurveyedReference {
                field_address,
                group_tag: *group_tag,
                name: name.clone(),
            });
        }
        let index_address = checked_add(field_address, TAG_REFERENCE_INDEX_OFFSET)?;
        let group_address = checked_add(field_address, TAG_REFERENCE_GROUP_OFFSET)?;
        let prior_index = prior_patch_and_original(self.prior, index_address, path);
        let prior_group = prior_patch_and_original(self.prior, group_address, path);
        if before == after && prior_index.is_none() && prior_group.is_none() {
            return Ok(());
        }
        let edited = self.reference_handle(after.as_ref(), path)?;
        if before.is_none() && prior_index.is_none() {
            if let Some((group_tag, _)) = &after {
                // A blank reference holds -1 at `+0xc`, which is not distinctive
                // enough to prove placement, so the fill waits for the survey.
                self.deferred_fills.push(DeferredFill {
                    field_address,
                    group_tag: *group_tag,
                    handle: edited,
                    path: path.to_owned(),
                });
            }
            return Ok(());
        }
        let expected = self.reference_handle(before.as_ref(), path)?;
        self.patch(
            index_address,
            &expected.to_le_bytes(),
            &edited.to_le_bytes(),
            path,
        )?;
        self.plan_reference_group(
            group_address,
            before.as_ref().map(|(group, _)| *group),
            after.as_ref().map(|(group, _)| *group),
            prior_group,
            path,
        )
    }

    /// The group half of a populated reference's edit. The engine matches a
    /// reference on its group as well as its index, so a change of group must
    /// reach `+0x0`. The slot is only overwritten when it already holds the
    /// shipped group (or the value a previous poke wrote): a value that
    /// disagrees means the encoding is not what we think, and nothing derived
    /// from it is written. An unchanged group never gates the edit, since
    /// `Planner::patch` has already proven placement through the index.
    pub(super) fn plan_reference_group(
        &mut self,
        group_address: u64,
        before_group: Option<u32>,
        after_group: Option<u32>,
        prior_group: Option<(&PokePatch, &[u8])>,
        path: &str,
    ) -> Result<(), String> {
        // Clearing a reference leaves its group alone (emptiness is the index
        // alone), unless a previous poke wrote the group: then the revert
        // restores what that poke found there.
        let desired = match (after_group, prior_group) {
            (Some(group), _) => group.to_le_bytes().to_vec(),
            (None, Some((_, original))) => original.to_vec(),
            (None, None) => return Ok(()),
        };
        let live = self.memory.read(group_address, 4)?;
        if live == desired {
            return Ok(());
        }
        let trusted = before_group.is_some_and(|group| live == group.to_le_bytes())
            || prior_group.is_some_and(|(patch, _)| live == patch.edited);
        if !trusted {
            return if after_group.is_some() && before_group != after_group {
                Err(format!(
                    "live tag-reference group does not match the shipped tag at {path}; a change of group cannot be verified"
                ))
            } else {
                Ok(())
            };
        }
        if !self.memory.is_writable(group_address, 4)? {
            return Err(format!("destination is not writable at {path}"));
        }
        self.patches.push(PokePatch {
            address: group_address,
            expected: live,
            edited: desired,
            field_path: path.to_owned(),
        });
        Ok(())
    }

    /// Walks the tag, then plans the fills of blank references that the walk
    /// deferred. This is the only entry point, so a deferred fill cannot be
    /// dropped by forgetting the second step.
    pub(super) fn plan(
        &mut self,
        baseline: TagStruct<'_>,
        edited: TagStruct<'_>,
        root_address: u64,
    ) -> Result<(), String> {
        self.plan_struct(baseline, edited, root_address, "")?;
        self.finish_deferred_references()
    }

    /// Fills blank references once at least one other reference in the tag
    /// shows the shipped group at `+0x0` and its target's handle at `+0xc`.
    /// With no such corroboration the layout is unproven for this tag and the
    /// fill is refused rather than written blind.
    pub(super) fn finish_deferred_references(&mut self) -> Result<(), String> {
        let fills = std::mem::take(&mut self.deferred_fills);
        let Some(first) = fills.first() else {
            return Ok(());
        };
        let corroborated = self
            .surveyed_references
            .iter()
            .any(|reference| self.reference_layout_agrees(reference));
        if !corroborated {
            return Err(format!("{UNCORROBORATED_REFERENCE_LAYOUT} {}", first.path));
        }
        for fill in &fills {
            let index_address = checked_add(fill.field_address, TAG_REFERENCE_INDEX_OFFSET)?;
            self.patch(
                index_address,
                &NULL_TAG_INDEX.to_le_bytes(),
                &fill.handle.to_le_bytes(),
                &fill.path,
            )?;
            // A blank reference's group slot holds whatever was last there,
            // so what it holds now is the expected value for the write.
            let group_address = checked_add(fill.field_address, TAG_REFERENCE_GROUP_OFFSET)?;
            let live = self.memory.read(group_address, 4)?;
            let desired = fill.group_tag.to_le_bytes();
            if live != desired {
                if !self.memory.is_writable(group_address, 4)? {
                    return Err(format!("destination is not writable at {}", fill.path));
                }
                self.patches.push(PokePatch {
                    address: group_address,
                    expected: live,
                    edited: desired.to_vec(),
                    field_path: fill.path.clone(),
                });
            }
        }
        Ok(())
    }

    /// Best effort: a reference whose target is not loaded, or whose bytes
    /// cannot be read, simply does not count.
    pub(super) fn reference_layout_agrees(&self, reference: &SurveyedReference) -> bool {
        let Ok(tag) = self.index.find(&reference.name, reference.group_tag) else {
            return false;
        };
        let Ok(live) = self.memory.read(reference.field_address, TAG_REFERENCE_SIZE) else {
            return false;
        };
        let word = |offset: u64| {
            let start = offset as usize;
            live.get(start..start + 4)
                .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
                .map(u32::from_le_bytes)
        };
        word(TAG_REFERENCE_GROUP_OFFSET) == Some(reference.group_tag)
            && word(TAG_REFERENCE_INDEX_OFFSET) == Some(tag.handle)
    }
}

pub(super) fn root_data_address(
    memory: &dyn RuntimeMemory,
    tag: &RuntimeTag,
    expected_size: usize,
) -> Result<u64, String> {
    let descriptor = memory.read(tag.root_descriptor, 12)?;
    let count = le_u32(&descriptor, 0);
    if count != 1 {
        return Err("load a mission first (root tag block is unavailable)".to_owned());
    }
    let data = memory.resolve_offset(le_u32(&descriptor, 4))?;
    let definition =
        memory.resolve_offset(le_u32(&descriptor, 8))?;
    memory
        .read(definition, 1)
        .map_err(|_| "root block definition is unreadable".to_owned())?;
    memory
        .read(data, expected_size)
        .map_err(|_| "root tag data is unreadable".to_owned())?;
    Ok(data)
}

/// The edit a poke plan is compiled for: the tag as shipped and as edited,
/// and the path and group it is loaded under in the game.
#[derive(Clone, Copy)]
pub(super) struct PokeEdit<'a> {
    pub(super) baseline: &'a TagFile,
    pub(super) edited: &'a TagFile,
    pub(super) tag_path: &'a str,
    pub(super) group_tag: u32,
}

pub(super) fn compile_plan(
    memory: &dyn RuntimeMemory,
    profile: RuntimeBuildProfile,
    index: &RuntimeTagIndex,
    string_ids: LoadStringIds<'_>,
    edit: PokeEdit<'_>,
    prior: Option<&LastPoke>,
) -> Result<PokePlan, String> {
    let PokeEdit { baseline, edited, tag_path, group_tag } = edit;
    let live_tag = index.find(tag_path, group_tag)?.clone();
    validate_runtime_tag_entry(memory, &live_tag)?;
    let root_address = root_data_address(memory, &live_tag, baseline.root().size())?;
    let normalized_path = normalize_tag_path(tag_path);
    let prior = prior.filter(|last| {
        last.originals.len() == last.plan.patches.len()
            && last.plan.identity == index.identity
            && last.plan.tag_path == normalized_path
            && last.plan.group_tag == group_tag
            && last.plan.tag_handle == live_tag.handle
            && last.plan.tag_entry_address == live_tag.entry_address
            && last.plan.tag_name_pointer == live_tag.name_pointer
            && last.plan.root_address == root_address
    });
    let mut planner = Planner::new(memory, index, string_ids, prior);
    planner.plan(baseline.root(), edited.root(), root_address)?;
    // A plan that restores a previous poke's string id writes one without
    // resolving a name, but it is still refused if the registry is rebuilt
    // before the write, so it records the registry state too.
    let string_id_registry = if planner.writes_string_ids {
        planner.string_ids.get()?.registry.clone()
    } else {
        None
    };
    planner
        .patches
        .sort_by_key(|patch| (patch.address, patch.edited.len()));
    for pair in planner.patches.windows(2) {
        let first_end = checked_add(pair[0].address, pair[0].edited.len() as u64)?;
        if first_end > pair[1].address {
            return Err(format!(
                "overlapping runtime patches at {} and {}",
                pair[0].field_path, pair[1].field_path
            ));
        }
    }
    let chain_originals = planner
        .patches
        .iter()
        .map(|patch| {
            prior.and_then(|last| {
                last.plan
                    .patches
                    .iter()
                    .position(|prior_patch| {
                        prior_patch.address == patch.address
                            && prior_patch.edited.len() == patch.edited.len()
                            && prior_patch.field_path == patch.field_path
                    })
                    .and_then(|index| last.originals.get(index).cloned())
            })
        })
        .collect();
    Ok(PokePlan {
        profile,
        identity: index.identity.clone(),
        tag_path: normalized_path,
        group_tag,
        tag_handle: live_tag.handle,
        tag_entry_address: live_tag.entry_address,
        tag_name_pointer: live_tag.name_pointer,
        root_address,
        patches: planner.patches,
        chain_originals,
        reference_targets: planner.reference_targets,
        string_id_registry,
    })
}

/// Whether what the plan's values denote is still what preflight saw: every
/// referenced tag still in its slot under the same salt and name, and the
/// string-id registry (`registry`, read now) in the state the plan's ids were
/// resolved in. Checked before a write and before an undo, which restores
/// preflight-era values.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn validate_plan_targets(
    memory: &dyn RuntimeMemory,
    plan: &PokePlan,
    registry: Option<&StringIdRegistry>,
) -> Result<(), String> {
    if plan
        .reference_targets
        .iter()
        .any(|target| validate_runtime_tag_entry(memory, target).is_err())
    {
        return Err("a referenced tag was unloaded or moved; run preflight again".to_owned());
    }
    if let Some(planned) = &plan.string_id_registry
        && registry != Some(planned)
    {
        return Err("the game's string ids were rebuilt; run preflight again".to_owned());
    }
    Ok(())
}
