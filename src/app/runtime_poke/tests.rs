use super::*;
use crate::core::document::apply::{add_block_element, apply_field_edit};
use std::cell::{Cell, RefCell};

struct MockMemory {
    bytes: RefCell<Vec<u8>>,
    fail_write: Cell<Option<usize>>,
    writes: Cell<usize>,
    writable: Cell<bool>,
}

impl MockMemory {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes: RefCell::new(bytes),
            fail_write: Cell::new(None),
            writes: Cell::new(0),
            writable: Cell::new(true),
        }
    }

    fn fail_once_at(&self, write: usize) {
        self.fail_write.set(Some(write));
        self.writes.set(0);
    }

    fn snapshot(&self) -> Vec<u8> {
        self.bytes.borrow().clone()
    }
}

impl RuntimeMemory for MockMemory {
    fn read(&self, address: u64, length: usize) -> Result<Vec<u8>, String> {
        let start = usize::try_from(address).map_err(|_| "bad mock address".to_owned())?;
        self.bytes
            .borrow()
            .get(start..start.saturating_add(length))
            .map(<[u8]>::to_vec)
            .ok_or_else(|| "bad mock read".to_owned())
    }

    fn is_writable(&self, _address: u64, _length: usize) -> Result<bool, String> {
        Ok(self.writable.get())
    }

    fn resolve_offset(&self, encoded: u32) -> Result<u64, String> {
        let (_, byte_offset) = encoded_offset_parts(encoded)?;
        Ok(byte_offset)
    }
}

impl RuntimeWriteMemory for MockMemory {
    fn write(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
        let attempt = self.writes.get();
        self.writes.set(attempt + 1);
        if self.fail_write.get() == Some(attempt) {
            self.fail_write.set(None);
            return Err("injected write failure".to_owned());
        }
        let start = usize::try_from(address).map_err(|_| "bad mock address".to_owned())?;
        let end = start
            .checked_add(bytes.len())
            .ok_or_else(|| "bad mock write".to_owned())?;
        let mut memory = self.bytes.borrow_mut();
        let destination = memory
            .get_mut(start..end)
            .ok_or_else(|| "bad mock write".to_owned())?;
        destination.copy_from_slice(bytes);
        Ok(())
    }
}

fn transaction_patches() -> Vec<PokePatch> {
    vec![
        PokePatch {
            address: 0,
            expected: vec![1, 1],
            edited: vec![9, 9],
            field_path: "a".to_owned(),
        },
        PokePatch {
            address: 4,
            expected: vec![2, 2],
            edited: vec![8, 8],
            field_path: "b".to_owned(),
        },
        PokePatch {
            address: 8,
            expected: vec![3, 3],
            edited: vec![7, 7],
            field_path: "c".to_owned(),
        },
    ]
}

fn last_poke_for_test(patch: PokePatch, original: Vec<u8>) -> LastPoke {
    LastPoke {
        plan: PokePlan {
            profile: CU2_PROFILE,
            identity: RuntimeIdentity {
                process_id: 1,
                creation_time: 2,
                module_base: 3,
                tag_table: 4,
            },
            tag_path: "objects/test".to_owned(),
            group_tag: u32::from_be_bytes(*b"test"),
            tag_handle: 5,
            tag_entry_address: 6,
            tag_name_pointer: 7,
            root_address: 8,
            patches: vec![patch],
            chain_originals: vec![None],
            reference_targets: Vec::new(),
            string_id_registry: None,
        },
        originals: vec![original],
    }
}

/// The profile table is searched by tag-module hash and the first match wins,
/// so a duplicate hash would silently shadow a profile, and a hash written in
/// the wrong case or length would never match at all — either way the profile
/// is dead code that looks alive.
#[test]
fn profile_table_hashes_are_unique_and_comparable() {
    let mut seen = Vec::new();
    for profile in PROFILES {
        assert_eq!(
            profile.dll_sha256.len(),
            64,
            "{} has a malformed tag-module hash",
            profile.label
        );
        assert!(
            profile
                .dll_sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'A'..=b'F').contains(&byte)),
            "{} must spell its tag-module hash in uppercase hex to match `format!(\"{{:X}}\")`",
            profile.label
        );
        assert!(
            !seen.contains(&profile.dll_sha256),
            "{} repeats a tag-module hash already claimed by an earlier profile",
            profile.label
        );
        seen.push(profile.dll_sha256);
    }
}

#[test]
fn checked_rva_math_rejects_overflow() {
    assert_eq!(
        checked_add(0x1_8000_0000, 0x0182_e1e8).unwrap(),
        0x1_8182_e1e8
    );
    assert!(checked_add(u64::MAX, 1).is_err());
    assert!(checked_index(u64::MAX - 3, 1, 8).is_err());
}

#[test]
fn runtime_name_pool_is_bounded_and_parsed_from_one_snapshot() {
    assert_eq!(runtime_name_pool_bounds(&[], u64::MAX).unwrap(), None);
    assert_eq!(
        runtime_name_pool_bounds(&[0x1234, 0x5678], u64::MAX).unwrap(),
        Some((0x1000, 0x6000))
    );
    assert_eq!(
        runtime_name_pool_bounds(
            &[0x1000, 0x1000 + MAX_RUNTIME_NAME_POOL_SPAN as u64],
            u64::MAX
        )
        .unwrap(),
        None
    );
    assert!(runtime_name_pool_bounds(&[u64::MAX], u64::MAX).is_err());

    let mut pool = vec![0u8; 32];
    pool[4..15].copy_from_slice(b"objects/foo");
    assert_eq!(
        runtime_name_from_pool(0x1000, &pool, 0x1004).unwrap(),
        "objects/foo"
    );
    assert!(runtime_name_from_pool(0x1000, &pool, 0x0fff).is_err());
}

#[test]
fn the_discovery_probe_does_not_count_zeroed_scalars_as_agreement() {
    // Impulse duration and rotation stay zero; only pushback is set.
    let mut shipped =
        TagFile::new(test_definition_path("haloreach_mcc/camera_shake.json")).unwrap();
    apply_field_edit(&mut shipped, "camera impulse/pushback", "1.5").unwrap();
    let mut compared = 0usize;
    let zeroed = MockMemory::new(vec![0u8; 0x1000]);
    assert!(probe_inline_scalars(&zeroed, shipped.root(), 0x100, "", &mut compared).is_err());

    let raw = shipped.root().raw();
    let mut bytes = vec![0u8; 0x1000];
    bytes[0x100..0x100 + raw.len()].copy_from_slice(raw);
    let live = MockMemory::new(bytes);
    let mut compared = 0usize;
    probe_inline_scalars(&live, shipped.root(), 0x100, "", &mut compared).unwrap();
    assert_eq!(compared, 1);
}

#[test]
fn field_spans_run_to_the_next_offset_or_the_struct_end() {
    let shipped =
        TagFile::new(test_definition_path("haloreach_mcc/camera_shake.json")).unwrap();
    let root = shipped.root();
    let spans = field_spans(root).unwrap();
    assert_eq!(spans.len(), root.fields_all().count());
    for ((offset, length), field) in spans.iter().zip(root.fields_all()) {
        assert_eq!(*offset, field.definition().offset() as usize);
        assert!(offset + length <= root.size());
    }
    // Explanations take no room, so the impulse struct starts at zero and
    // runs to the shake struct.
    let impulse = root
        .fields_all()
        .position(|field| field.field_type() == TagFieldType::Struct)
        .unwrap();
    assert_eq!(spans[impulse], (0, 40));
}

#[test]
fn the_name_pool_stops_at_the_end_of_the_region_holding_the_last_name() {
    // The last name sits at 0x5678 in a region that ends at 0x6000; the
    // name allowance would otherwise carry the read on to 0x7000.
    assert_eq!(
        runtime_name_pool_bounds(&[0x1234, 0x5678], 0x6000).unwrap(),
        Some((0x1000, 0x5000))
    );
}

#[test]
fn stale_entries_and_tags_missing_from_the_cached_index_refresh_it() {
    assert!(should_refresh_runtime_index(RUNTIME_CACHE_STALE));
    assert!(should_refresh_runtime_index(
        "runtime address cache is stale: unreadable"
    ));
    assert!(should_refresh_runtime_index("tag is not loaded"));
    // A referenced tag loaded after the index was built is only missing
    // from the cached index, so it gets one rediscovery as well.
    assert!(should_refresh_runtime_index(
        "referenced tag is not loaded at barrels/projectile: objects\\a"
    ));
    assert!(!should_refresh_runtime_index(
        "live value conflicts with the shipped tag at barrels/projectile"
    ));
}

#[test]
fn encoded_offset_uses_top_nibble_and_word_units() {
    struct Memory;
    impl RuntimeMemory for Memory {
        fn read(&self, _address: u64, _length: usize) -> Result<Vec<u8>, String> {
            unreachable!()
        }
        fn is_writable(&self, _address: u64, _length: usize) -> Result<bool, String> {
            Ok(true)
        }
        fn resolve_offset(&self, encoded: u32) -> Result<u64, String> {
            let bases = [0x1000u64, 0x8000];
            let (segment, byte_offset) = encoded_offset_parts(encoded)?;
            checked_add(bases[segment], byte_offset)
        }
    }
    assert_eq!(Memory.resolve_offset(0x0000_0003).unwrap(), 0x100c);
    assert_eq!(Memory.resolve_offset(0x1000_0003).unwrap(), 0x4000_800c);
    assert_eq!(
        encoded_offset_parts(0xa123_4567).unwrap(),
        (10, 0x2_848d_159c)
    );
    assert_eq!(
        encoded_offset_parts(0xebd8_5054).unwrap(),
        (14, 0x3_af61_4150)
    );
    assert_eq!(
        checked_add(0x7ffb_4000_0000, 0x3_af61_4150).unwrap(),
        0x7ffe_ef61_4150
    );
    assert!(encoded_offset_parts(u32::MAX).is_err());
}

#[test]
fn path_normalization_matches_runtime_and_browser_forms() {
    assert_eq!(
        normalize_tag_path(r"\Game\Tags\Objects\Weapons\Pistol.weapon"),
        r"objects\weapons\pistol"
    );
    assert_eq!(
        normalize_tag_path("/Meteorite/Content/Tags/levels/a/scenario.scenario"),
        r"levels\a\scenario"
    );
    assert_eq!(normalize_tag_path(r"objects\a\biped"), r"objects\a\biped");
}

#[test]
fn lookup_requires_path_and_group() {
    let index = RuntimeTagIndex::new(
        RuntimeIdentity {
            process_id: 1,
            creation_time: 2,
            module_base: 3,
            tag_table: 4,
        },
        vec![
            RuntimeTag {
                path: "objects/a".to_owned(),
                group_tag: 10,
                handle: 1,
                entry_address: 100,
                name_pointer: 1_000,
                root_descriptor: 124,
            },
            RuntimeTag {
                path: "objects/a".to_owned(),
                group_tag: 11,
                handle: 2,
                entry_address: 200,
                name_pointer: 2_000,
                root_descriptor: 224,
            },
        ],
    );
    assert_eq!(index.find("objects/a.weapon", 10).unwrap().handle, 1);
    assert_eq!(index.find("objects/a.weapon", 11).unwrap().handle, 2);
    assert!(index.find("objects/a.weapon", 12).is_err());
}

const REFERENCE_DEFINITION: u64 = 0x40;
const REFERENCE_ROOT: u64 = 0x100;
const REFERENCE_EFFECT: u64 = 0x200;
const REFERENCE_SOUNDS: u64 = 0x400;
const REFERENCE_SOUND_STRIDE: u64 = 44;
const REFERENCE_PATHS: [&str; 2] = [
    "effects[0]/sounds[0]/tag (effect or sound)",
    "effects[0]/sounds[1]/tag (effect or sound)",
];

fn group(fourcc: [u8; 4]) -> u32 {
    u32::from_be_bytes(fourcc)
}

/// Three loaded tags (two effects, one sound) and their live entries.
fn reference_tags() -> Vec<RuntimeTag> {
    vec![
        RuntimeTag {
            path: "effects\\a".to_owned(),
            group_tag: group(*b"effe"),
            handle: 0x1111_0001,
            entry_address: 0x800,
            name_pointer: 0x9000,
            root_descriptor: 0x800 + TAG_ENTRY_ROOT_OFFSET,
        },
        RuntimeTag {
            path: "sound\\b".to_owned(),
            group_tag: group(*b"snd!"),
            handle: 0x2222_0002,
            entry_address: 0x840,
            name_pointer: 0x9100,
            root_descriptor: 0x840 + TAG_ENTRY_ROOT_OFFSET,
        },
        RuntimeTag {
            path: "effects\\c".to_owned(),
            group_tag: group(*b"effe"),
            handle: 0x3333_0003,
            entry_address: 0x880,
            name_pointer: 0x9200,
            root_descriptor: 0x880 + TAG_ENTRY_ROOT_OFFSET,
        },
    ]
}

fn put_u32(bytes: &mut [u8], address: u64, value: u32) {
    let start = address as usize;
    bytes[start..start + 4].copy_from_slice(&value.to_le_bytes());
}

/// Live memory for a material_effects tag with one effect holding two
/// sounds. `live_references` gives each sound's live group word and index.
fn reference_memory(live_references: [(u32, u32); 2]) -> MockMemory {
    let mut bytes = vec![0u8; 0x1000];
    put_u32(&mut bytes, REFERENCE_ROOT, 1);
    put_u32(&mut bytes, REFERENCE_ROOT + 4, (REFERENCE_EFFECT / 4) as u32);
    put_u32(&mut bytes, REFERENCE_ROOT + 8, (REFERENCE_DEFINITION / 4) as u32);
    // `old materials` and `effects` stay empty; `sounds` holds two.
    put_u32(&mut bytes, REFERENCE_EFFECT + 12, 2);
    put_u32(&mut bytes, REFERENCE_EFFECT + 16, (REFERENCE_SOUNDS / 4) as u32);
    put_u32(&mut bytes, REFERENCE_EFFECT + 20, (REFERENCE_DEFINITION / 4) as u32);
    for (index, (group_word, handle)) in live_references.into_iter().enumerate() {
        let element = REFERENCE_SOUNDS + REFERENCE_SOUND_STRIDE * index as u64;
        put_u32(&mut bytes, element + TAG_REFERENCE_GROUP_OFFSET, group_word);
        put_u32(&mut bytes, element + TAG_REFERENCE_INDEX_OFFSET, handle);
        // The secondary reference is blank.
        put_u32(&mut bytes, element + 16 + TAG_REFERENCE_INDEX_OFFSET, NULL_TAG_INDEX);
    }
    for tag in reference_tags() {
        let entry = tag.entry_address as usize;
        bytes[entry..entry + 2].copy_from_slice(&((tag.handle >> 16) as u16).to_le_bytes());
        put_u32(&mut bytes, tag.entry_address + TAG_ENTRY_GROUP_OFFSET, tag.group_tag);
        let name = entry + TAG_ENTRY_NAME_OFFSET as usize;
        bytes[name..name + 8].copy_from_slice(&tag.name_pointer.to_le_bytes());
    }
    MockMemory::new(bytes)
}

/// A shipped and an edited material_effects tag whose two sound
/// references name the given tags (`None` is blank).
fn reference_tag_pair(shipped: [Option<&str>; 2], edited: [Option<&str>; 2]) -> (TagFile, TagFile) {
    let mut baseline =
        TagFile::new(test_definition_path("haloreach_mcc/material_effects.json")).unwrap();
    add_block_element(&mut baseline, "effects").unwrap();
    add_block_element(&mut baseline, "effects[0]/sounds").unwrap();
    add_block_element(&mut baseline, "effects[0]/sounds").unwrap();
    for (path, value) in REFERENCE_PATHS.iter().zip(shipped) {
        if let Some(value) = value {
            apply_field_edit(&mut baseline, path, value).unwrap();
        }
    }
    let bytes = baseline.write_to_bytes().unwrap();
    let mut changed = TagFile::read_from_bytes(&bytes).unwrap();
    for (path, (before, after)) in REFERENCE_PATHS.iter().zip(shipped.into_iter().zip(edited)) {
        if before != after {
            apply_field_edit(&mut changed, path, after.unwrap_or("")).unwrap();
        }
    }
    (baseline, changed)
}

fn plan_references(
    memory: &MockMemory,
    baseline: &TagFile,
    edited: &TagFile,
) -> Result<Vec<PokePatch>, String> {
    let index = RuntimeTagIndex::new(
        RuntimeIdentity {
            process_id: 1,
            creation_time: 2,
            module_base: 3,
            tag_table: 4,
        },
        reference_tags(),
    );
    // A reference edit must plan without reading the string-id registry,
    // so a registry that cannot be read fails the test.
    let string_ids = || -> Result<Arc<RuntimeStringIdIndex>, String> {
        Err("the string-id registry was read".to_owned())
    };
    let mut planner = Planner::new(memory, &index, &string_ids, None);
    planner.plan(baseline.root(), edited.root(), REFERENCE_ROOT)?;
    Ok(planner.patches)
}

fn patch_at(patches: &[PokePatch], address: u64) -> Option<&PokePatch> {
    patches.iter().find(|patch| patch.address == address)
}

#[test]
fn filling_a_blank_reference_writes_its_index_and_group_once_another_reference_confirms_the_layout() {
    let (baseline, edited) = reference_tag_pair(
        [Some("effects\\a.effect"), None],
        [Some("effects\\a.effect"), Some("sound\\b.sound")],
    );
    let memory = reference_memory([(group(*b"effe"), 0x1111_0001), (0, NULL_TAG_INDEX)]);
    let patches = plan_references(&memory, &baseline, &edited).unwrap();

    let blank = REFERENCE_SOUNDS + REFERENCE_SOUND_STRIDE;
    assert_eq!(patches.len(), 2, "{patches:?}");
    let index = patch_at(&patches, blank + TAG_REFERENCE_INDEX_OFFSET).unwrap();
    assert_eq!(index.expected, NULL_TAG_INDEX.to_le_bytes());
    assert_eq!(index.edited, 0x2222_0002u32.to_le_bytes());
    let group_patch = patch_at(&patches, blank + TAG_REFERENCE_GROUP_OFFSET).unwrap();
    assert_eq!(group_patch.expected, 0u32.to_le_bytes());
    assert_eq!(group_patch.edited, group(*b"snd!").to_le_bytes());
}

#[test]
fn filling_a_blank_reference_is_refused_when_no_other_reference_confirms_the_layout() {
    let (baseline, edited) = reference_tag_pair(
        [Some("effects\\a.effect"), None],
        [Some("effects\\a.effect"), Some("sound\\b.sound")],
    );
    // The populated reference does not hold its target's handle at +0xc,
    // so nothing in the tag vouches for the layout.
    let memory = reference_memory([(group(*b"effe"), 0), (0, NULL_TAG_INDEX)]);
    let error = plan_references(&memory, &baseline, &edited).unwrap_err();
    assert!(error.starts_with(UNCORROBORATED_REFERENCE_LAYOUT), "{error}");
}

#[test]
fn retargeting_a_reference_to_another_group_writes_the_group_as_well_as_the_index() {
    let (baseline, edited) = reference_tag_pair(
        [Some("effects\\a.effect"), None],
        [Some("sound\\b.sound"), None],
    );
    let memory = reference_memory([(group(*b"effe"), 0x1111_0001), (0, NULL_TAG_INDEX)]);
    let patches = plan_references(&memory, &baseline, &edited).unwrap();

    assert_eq!(patches.len(), 2, "{patches:?}");
    let index = patch_at(&patches, REFERENCE_SOUNDS + TAG_REFERENCE_INDEX_OFFSET).unwrap();
    assert_eq!(index.expected, 0x1111_0001u32.to_le_bytes());
    assert_eq!(index.edited, 0x2222_0002u32.to_le_bytes());
    let group_patch = patch_at(&patches, REFERENCE_SOUNDS + TAG_REFERENCE_GROUP_OFFSET).unwrap();
    assert_eq!(group_patch.expected, group(*b"effe").to_le_bytes());
    assert_eq!(group_patch.edited, group(*b"snd!").to_le_bytes());
}

#[test]
fn a_change_of_group_is_refused_when_the_live_group_slot_disagrees_with_the_shipped_tag() {
    let (baseline, edited) = reference_tag_pair(
        [Some("effects\\a.effect"), None],
        [Some("sound\\b.sound"), None],
    );
    let memory = reference_memory([(0, 0x1111_0001), (0, NULL_TAG_INDEX)]);
    let error = plan_references(&memory, &baseline, &edited).unwrap_err();
    assert!(error.contains("change of group cannot be verified"), "{error}");
}

#[test]
fn retargeting_within_a_group_writes_only_the_index_even_when_the_group_slot_disagrees() {
    let (baseline, edited) = reference_tag_pair(
        [Some("effects\\a.effect"), None],
        [Some("effects\\c.effect"), None],
    );
    let memory = reference_memory([(0, 0x1111_0001), (0, NULL_TAG_INDEX)]);
    let patches = plan_references(&memory, &baseline, &edited).unwrap();
    assert_eq!(patches.len(), 1, "{patches:?}");
    assert_eq!(patches[0].address, REFERENCE_SOUNDS + TAG_REFERENCE_INDEX_OFFSET);
    assert_eq!(patches[0].edited, 0x3333_0003u32.to_le_bytes());
}

#[test]
fn cached_tag_address_is_rejected_when_its_entry_identity_changes() {
    let mut bytes = vec![0u8; 128];
    let entry = 32usize;
    bytes[entry..entry + 2].copy_from_slice(&0x1234u16.to_le_bytes());
    bytes[entry + TAG_ENTRY_GROUP_OFFSET as usize..entry + TAG_ENTRY_GROUP_OFFSET as usize + 4]
        .copy_from_slice(&0x7061_6577u32.to_le_bytes());
    bytes[entry + TAG_ENTRY_NAME_OFFSET as usize..entry + TAG_ENTRY_NAME_OFFSET as usize + 8]
        .copy_from_slice(&0x7788u64.to_le_bytes());
    let memory = MockMemory::new(bytes);
    let tag = RuntimeTag {
        path: "objects/a".to_owned(),
        group_tag: 0x7061_6577,
        handle: 0x1234_0007,
        entry_address: entry as u64,
        name_pointer: 0x7788,
        root_descriptor: (entry as u64) + TAG_ENTRY_ROOT_OFFSET,
    };
    validate_runtime_tag_entry(&memory, &tag).unwrap();

    memory.bytes.borrow_mut()[entry + TAG_ENTRY_GROUP_OFFSET as usize] ^= 1;
    assert_eq!(
        validate_runtime_tag_entry(&memory, &tag).unwrap_err(),
        RUNTIME_CACHE_STALE
    );
}

#[test]
fn reference_only_edit_inside_a_block_is_not_structural() {
    let mut baseline =
        TagFile::new(test_definition_path("haloreach_mcc/material_effects.json")).unwrap();
    add_block_element(&mut baseline, "effects").unwrap();
    add_block_element(&mut baseline, "effects[0]/effects").unwrap();
    apply_field_edit(
        &mut baseline,
        "effects[0]/effects[0]/tag (effect or sound)",
        "effects\\weapons\\first.effect",
    )
    .unwrap();

    let bytes = baseline.write_to_bytes().unwrap();
    let mut edited = TagFile::read_from_bytes(&bytes).unwrap();
    apply_field_edit(
        &mut edited,
        "effects[0]/effects[0]/tag (effect or sound)",
        "effects\\weapons\\second.effect",
    )
    .unwrap();

    validate_poke_structure(baseline.root(), edited.root(), "").unwrap();
}

#[test]
fn changed_block_count_is_structural() {
    let baseline =
        TagFile::new(test_definition_path("haloreach_mcc/material_effects.json")).unwrap();
    let bytes = baseline.write_to_bytes().unwrap();
    let mut edited = TagFile::read_from_bytes(&bytes).unwrap();
    add_block_element(&mut edited, "effects").unwrap();

    let error = validate_poke_structure(baseline.root(), edited.root(), "").unwrap_err();
    assert!(error.contains("structural edit cannot be poked"), "{error}");
}

#[test]
fn reorder_classifier_does_not_treat_content_edits_as_reorders() {
    assert!(!unique_permutation_reordered(&[1, 2], &[1, 3]));
    assert!(unique_permutation_reordered(&[1, 2], &[2, 1]));
    assert!(!unique_permutation_reordered(&[1, 1], &[1, 1]));
    assert!(!unique_permutation_reordered(&[1, 1], &[1, 2]));
}

#[test]
fn preflight_conflict_blocks_all_writes() {
    let memory = MockMemory::new(vec![1, 1, 0, 0, 5, 5, 0, 0, 3, 3]);
    let result = apply_transaction(&memory, &transaction_patches());
    assert!(result.unwrap_err().contains("live value conflict"));
    assert_eq!(memory.writes.get(), 0);
    assert_eq!(memory.snapshot(), vec![1, 1, 0, 0, 5, 5, 0, 0, 3, 3]);
}

/// The planner the patch tests plan into: no tags, and a string-id registry
/// that is never read (the tests resolve names through their own index).
fn patch_planner<'a>(
    memory: &'a MockMemory,
    index: &'a RuntimeTagIndex,
    prior: Option<&'a LastPoke>,
) -> Planner<'a> {
    static UNREAD: fn() -> Result<Arc<RuntimeStringIdIndex>, String> =
        || Err("the string-id registry was read".to_owned());
    Planner::new(memory, index, &UNREAD, prior)
}

fn empty_index() -> RuntimeTagIndex {
    RuntimeTagIndex::new(
        RuntimeIdentity { process_id: 1, creation_time: 2, module_base: 3, tag_table: 4 },
        Vec::new(),
    )
}

#[test]
fn trusted_previous_poke_can_be_replaced_or_reverted() {
    let prior_patch = PokePatch {
        address: 0,
        expected: vec![1],
        edited: vec![2],
        field_path: "projectile".to_owned(),
    };
    let prior = last_poke_for_test(prior_patch, vec![1]);

    let memory = MockMemory::new(vec![2]);
    let index = empty_index();
    let mut replacement = patch_planner(&memory, &index, Some(&prior));
    replacement.patch(0, &[1], &[3], "projectile").unwrap();
    assert_eq!(replacement.patches[0].expected, vec![2]);
    assert_eq!(replacement.patches[0].edited, vec![3]);

    let mut revert = patch_planner(&memory, &index, Some(&prior));
    revert.patch(0, &[1], &[1], "projectile").unwrap();
    assert_eq!(revert.patches[0].expected, vec![2]);
    assert_eq!(revert.patches[0].edited, vec![1]);
}

#[test]
fn string_id_patch_uses_verified_runtime_values() {
    let memory = MockMemory::new(0x0000_17d2u32.to_le_bytes().to_vec());
    let string_ids = RuntimeStringIdIndex {
        by_name: HashMap::from([
            (b"warthog_d".to_vec(), 0x0000_17d2),
            (b"fork_d".to_vec(), 0x0000_1677),
        ]),
        registry: None,
    };
    let index = empty_index();
    let mut planner = patch_planner(&memory, &index, None);
    planner
        .patch_string_id(
            &string_ids,
            StringIdChange { address: 0, before: "warthog_d", after: "fork_d", path: "unit/seats[0]/label" },
        )
        .unwrap();
    let patches = planner.patches;

    assert_eq!(patches.len(), 1);
    assert_eq!(patches[0].expected, 0x0000_17d2u32.to_le_bytes());
    assert_eq!(patches[0].edited, 0x0000_1677u32.to_le_bytes());
}

#[test]
fn string_id_patch_rejects_unloaded_or_conflicting_values() {
    let string_ids = RuntimeStringIdIndex {
        by_name: HashMap::from([(b"warthog_d".to_vec(), 0x0000_17d2)]),
        registry: None,
    };
    let memory = MockMemory::new(0x0000_17d2u32.to_le_bytes().to_vec());
    let index = empty_index();
    let missing = patch_planner(&memory, &index, None)
        .patch_string_id(
            &string_ids,
            StringIdChange { address: 0, before: "warthog_d", after: "not_loaded", path: "label" },
        )
        .unwrap_err();
    assert!(missing.contains("is not registered"), "{missing}");

    let string_ids = RuntimeStringIdIndex {
        by_name: HashMap::from([
            (b"warthog_d".to_vec(), 0x0000_17d2),
            (b"fork_d".to_vec(), 0x0000_1677),
        ]),
        registry: None,
    };
    let memory = MockMemory::new(0x0000_2222u32.to_le_bytes().to_vec());
    let conflict = patch_planner(&memory, &index, None)
        .patch_string_id(
            &string_ids,
            StringIdChange { address: 0, before: "warthog_d", after: "fork_d", path: "label" },
        )
        .unwrap_err();
    assert!(conflict.contains("live value conflicts"), "{conflict}");
}

#[test]
fn string_id_names_use_engine_normalization_and_none_encoding() {
    let string_ids = RuntimeStringIdIndex {
        by_name: HashMap::from([(b"fork_d".to_vec(), 0x0000_1677)]),
        registry: None,
    };
    assert_eq!(string_ids.resolve("FORK-D").unwrap(), 0x0000_1677);
    assert_eq!(string_ids.resolve("fork d").unwrap(), 0x0000_1677);
    assert_eq!(string_ids.resolve("").unwrap(), u32::MAX);
    assert!(string_ids.resolve(&"x".repeat(128)).is_err());
}

#[test]
fn an_empty_string_id_resolves_to_the_id_the_game_registered_for_it() {
    let string_ids = RuntimeStringIdIndex {
        by_name: HashMap::from([(Vec::new(), 0), (b"fork_d".to_vec(), 0x0000_1677)]),
        registry: None,
    };
    assert_eq!(string_ids.resolve("").unwrap(), 0);
}

#[test]
fn engine_string_id_hashtable_parser_walks_nodes_and_rejects_corrupt_chains() {
    let table_address = 0x0000_0001_0000_0000u64;
    let buckets_size = STRING_ID_BUCKET_COUNT * 8;
    let nodes_start = STRING_ID_TABLE_HEADER_SIZE + buckets_size;
    let allocation_size = nodes_start + STRING_ID_MAX_ENTRIES * STRING_ID_NODE_SIZE;
    let mut table = vec![0u8; allocation_size];
    table[0..4].copy_from_slice(&(STRING_ID_BUCKET_COUNT as u32).to_le_bytes());
    table[4..8].copy_from_slice(&(STRING_ID_MAX_ENTRIES as u32).to_le_bytes());
    table[8..16].copy_from_slice(&(STRING_ID_VALUE_SIZE as u64).to_le_bytes());

    let node_address = table_address + nodes_start as u64;
    table[STRING_ID_TABLE_HEADER_SIZE..STRING_ID_TABLE_HEADER_SIZE + 8]
        .copy_from_slice(&node_address.to_le_bytes());
    table[nodes_start..nodes_start + 8].copy_from_slice(&0x0000_1677u64.to_le_bytes());
    table[nodes_start + 0x18..nodes_start + 0x1c].copy_from_slice(&0u32.to_le_bytes());

    let parsed = parse_runtime_string_id_table(table_address, &table, b"fork_d\0", 1).unwrap();
    assert_eq!(parsed.by_name.len(), 1);
    assert_eq!(parsed.resolve("fork_d").unwrap(), 0x0000_1677);

    table[nodes_start + 0x10..nodes_start + 0x18].copy_from_slice(&node_address.to_le_bytes());
    let error = parse_runtime_string_id_table(table_address, &table, b"fork_d\0", 1).unwrap_err();
    assert!(error.contains("corrupt chain"), "{error}");
}

#[test]
fn previous_poke_does_not_allow_an_unrelated_live_value() {
    let prior = last_poke_for_test(
        PokePatch {
            address: 0,
            expected: vec![1],
            edited: vec![2],
            field_path: "projectile".to_owned(),
        },
        vec![1],
    );
    let memory = MockMemory::new(vec![4]);
    let index = empty_index();
    let error = patch_planner(&memory, &index, Some(&prior))
        .patch(0, &[1], &[3], "projectile")
        .unwrap_err();
    assert!(error.contains("conflicts with the shipped tag"), "{error}");
}

#[test]
fn already_edited_values_are_idempotent_and_undo_is_safe() {
    let memory = MockMemory::new(vec![1, 1, 0, 0, 8, 8, 0, 0, 3, 3]);
    let patches = transaction_patches();
    let (originals, report) = apply_transaction(&memory, &patches).unwrap();
    assert_eq!(report.written_fields, 2);
    assert_eq!(report.skipped_fields, 1);
    assert_eq!(memory.snapshot(), vec![9, 9, 0, 0, 8, 8, 0, 0, 7, 7]);
    let undo = undo_transaction(&memory, &patches, &originals).unwrap();
    assert_eq!(undo.written_fields, 2);
    assert_eq!(memory.snapshot(), vec![1, 1, 0, 0, 8, 8, 0, 0, 3, 3]);
}

#[test]
fn every_forward_write_failure_rolls_back_in_reverse() {
    let original = vec![1, 1, 0, 0, 2, 2, 0, 0, 3, 3];
    for fail_at in 0..3 {
        let memory = MockMemory::new(original.clone());
        memory.fail_once_at(fail_at);
        let error = apply_transaction(&memory, &transaction_patches()).unwrap_err();
        assert!(error.contains("rolled back"), "{error}");
        assert_eq!(memory.snapshot(), original, "failure at write {fail_at}");
    }
}

#[test]
fn undo_failure_reapplies_already_restored_bytes() {
    let original = vec![1, 1, 0, 0, 2, 2, 0, 0, 3, 3];
    let memory = MockMemory::new(original);
    let patches = transaction_patches();
    let (originals, _) = apply_transaction(&memory, &patches).unwrap();
    let edited = memory.snapshot();
    memory.fail_once_at(1);
    let error = undo_transaction(&memory, &patches, &originals).unwrap_err();
    assert!(error.contains("re-applied"), "{error}");
    assert_eq!(memory.snapshot(), edited);
}

/// Poke re-checks what the plan's values denote, not only the bytes they
/// overwrite: a referenced tag whose slot was reused, or a string-id
/// registry rebuilt since preflight, refuses the write.
#[test]
fn a_poke_refuses_when_a_referenced_tag_or_the_string_ids_moved_since_preflight() {
    let group_tag = u32::from_be_bytes(*b"weap");
    let mut entry = vec![0u8; TAG_ENTRY_ROOT_OFFSET as usize];
    entry[0..2].copy_from_slice(&0x1234u16.to_le_bytes());
    entry[4..8].copy_from_slice(&group_tag.to_le_bytes());
    entry[0x10..0x18].copy_from_slice(&0x5000u64.to_le_bytes());
    let memory = MockMemory::new(entry);
    let registry = StringIdRegistry {
        table_address: 1,
        storage_address: 2,
        strings_address: 3,
        count: 4,
        storage_used: 5,
    };
    let mut plan = last_poke_for_test(transaction_patches().remove(0), vec![1, 1]).plan;
    plan.reference_targets = vec![RuntimeTag {
        path: "objects\\weapon".to_owned(),
        group_tag,
        handle: 0x1234_0007,
        entry_address: 0,
        name_pointer: 0x5000,
        root_descriptor: TAG_ENTRY_ROOT_OFFSET,
    }];
    plan.string_id_registry = Some(registry.clone());
    validate_plan_targets(&memory, &plan, Some(&registry)).unwrap();

    // The registry was rebuilt (or cannot be read at all).
    let grown = StringIdRegistry { count: 5, ..registry };
    assert!(validate_plan_targets(&memory, &plan, Some(&grown)).unwrap_err().contains("string ids"));
    assert!(validate_plan_targets(&memory, &plan, None).is_err());

    // The referenced tag's slot was reused under a new salt.
    memory.bytes.borrow_mut()[0..2].copy_from_slice(&0x1235u16.to_le_bytes());
    assert!(
        validate_plan_targets(&memory, &plan, Some(&registry))
            .unwrap_err()
            .contains("referenced tag")
    );

    // A plan that writes no string id does not care about the registry.
    memory.bytes.borrow_mut()[0..2].copy_from_slice(&0x1234u16.to_le_bytes());
    plan.string_id_registry = None;
    validate_plan_targets(&memory, &plan, None).unwrap();
}

/// A remote address reaches the memory calls whole, or not at all.
#[cfg(windows)]
#[test]
fn a_remote_address_becomes_a_pointer_only_when_it_fits() {
    let address = 0x7ff6_1234_5678u64;
    match usize::try_from(address) {
        Ok(fits) => assert_eq!(platform::remote_pointer(address).unwrap() as usize, fits),
        Err(_) => assert!(platform::remote_pointer(address).is_err()),
    }
}

/// The real process-memory calls, on buffers of this process: a read
/// and a write land, and a committed read-only page reads but is
/// reported as not writable (rather than failing) and refuses a write.
#[cfg(windows)]
#[test]
fn process_memory_reads_writes_and_reports_a_read_only_page_as_not_writable() {
    use windows::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READONLY, VirtualAlloc, VirtualFree,
    };

    let memory = platform::current_process_memory().unwrap();
    let mut controlled = [1u8, 2, 3, 4];
    let address = controlled.as_mut_ptr() as usize as u64;
    assert_eq!(memory.read(address, 4).unwrap(), [1, 2, 3, 4]);
    assert_eq!(memory.is_writable(address, 4), Ok(true));
    memory.write(address, &[9, 8, 7, 6]).unwrap();
    assert_eq!(memory.read(address, 4).unwrap(), [9, 8, 7, 6]);
    assert_eq!(std::hint::black_box(controlled), [9, 8, 7, 6]);

    // SAFETY: a fresh page of this process, released below and never
    // dereferenced here.
    let page = unsafe {
        VirtualAlloc(None, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READONLY)
    };
    assert!(!page.is_null());
    let page_address = page as usize as u64;
    let read = memory.read(page_address, 4);
    let writable = memory.is_writable(page_address, 4);
    let write = memory.write(page_address, &[1, 2, 3, 4]);
    // SAFETY: the page allocated above, released once.
    unsafe {
        VirtualFree(page, 0, MEM_RELEASE).unwrap();
    }
    assert_eq!(read, Ok(vec![0; 4]));
    assert_eq!(writable, Ok(false));
    assert!(write.is_err());
}

#[cfg(windows)]
#[test]
#[ignore = "requires the exact supported Campaign Evolved CU2 build with a mission loaded"]
fn manual_cu2_enumerates_live_tags_without_writing() {
    let count = platform::manual_read_only_discovery().unwrap();
    assert!(count > 0);
}

#[cfg(windows)]
#[test]
#[ignore = "requires the exact supported Campaign Evolved CU2 build with a mission loaded"]
fn manual_cu2_reports_a_live_root_descriptor_without_writing() {
    for path in [
        "objects/weapons/rifle/assault_rifle/assault_rifle",
        "objects/weapons/support_high/rocket_launcher/projectiles/rocket_launcher_rocket",
    ] {
        eprintln!(
            "{path}\n{}",
            platform::manual_read_only_root_diagnostic(path).unwrap()
        );
    }
}

#[cfg(windows)]
#[test]
#[ignore = "requires the exact supported Campaign Evolved CU2 build with a mission loaded"]
fn manual_cu2_reuses_validated_runtime_address_cache_without_writing() {
    eprintln!("{}", platform::manual_read_only_cache_diagnostic().unwrap());
}

#[cfg(windows)]
#[test]
#[ignore = "requires the exact supported Campaign Evolved CU2 build with a mission loaded"]
fn manual_cu2_reads_and_cross_checks_engine_string_id_registry_without_writing() {
    eprintln!(
        "{}",
        platform::manual_read_only_string_id_index_diagnostic().unwrap()
    );
}

/// The Campaign Evolved containers named by `BLAM_TEST_CE`, mounted.
#[cfg(windows)]
fn manual_mount_ce() -> crate::core::source::LoadedSourceData {
    let paks = crate::core::test_kits::ce_paks();
    let definitions = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("definitions");
    let names = TagNameIndex::load_from_definitions(&definitions);
    crate::core::source::load_iostore_container_set(paks, &names, &definitions)
        .expect("mount Campaign Evolved containers (set BLAM_TEST_CE)")
}

/// The entry of `group` at `path`. Paths compare after normalizing both
/// sides, which spells them with backslashes.
#[cfg(windows)]
fn manual_find_entry(
    loaded: &crate::core::source::LoadedSourceData,
    group: [u8; 4],
    path: &str,
) -> TagEntry {
    let group = u32::from_be_bytes(group);
    let wanted = normalize_tag_path(path);
    loaded
        .entries
        .iter()
        .find(|entry| entry.group_tag == group && normalize_tag_path(&entry.display_path) == wanted)
        .cloned()
        .unwrap_or_else(|| panic!("find {path}"))
}

#[cfg(windows)]
#[test]
#[ignore = "temporarily writes and immediately restores the live CU2 assault-rifle projectile reference"]
fn manual_cu2_pokes_and_undoes_assault_rifle_projectile_reference() {
    fn find_reference_path(st: TagStruct<'_>, parent: &str, wanted_name: &str) -> Option<String> {
        for field in st.fields_all() {
            let path = field_path(parent, field);
            if field.field_type() == TagFieldType::TagReference
                && field.clean_name().eq_ignore_ascii_case(wanted_name)
            {
                return Some(path);
            }
            if let Some(nested) = field.as_struct()
                && let Some(found) = find_reference_path(nested, &path, wanted_name)
            {
                return Some(found);
            }
            if let Some(array) = field.as_array() {
                for index in 0..array.len() {
                    if let Some(found) = find_reference_path(
                        array.element(index).unwrap(),
                        &format!("{path}[{index}]"),
                        wanted_name,
                    ) {
                        return Some(found);
                    }
                }
            }
            if let Some(block) = field.as_block() {
                for index in 0..block.len() {
                    if let Some(found) = find_reference_path(
                        block.element(index).unwrap(),
                        &format!("{path}[{index}]"),
                        wanted_name,
                    ) {
                        return Some(found);
                    }
                }
            }
        }
        None
    }

    let loaded = manual_mount_ce();
    let entry = manual_find_entry(&loaded, *b"weap", "objects\\weapons\\rifle\\assault_rifle\\assault_rifle");
    let mut edited = read_entry(&loaded.source, &entry).expect("read shipped assault rifle");
    let projectile_path = find_reference_path(edited.root(), "", "projectile")
        .expect("find projectile tag-reference field");
    apply_field_edit(
        &mut edited,
        &projectile_path,
        "objects/weapons/support_high/rocket_launcher/projectiles/rocket_launcher_rocket.projectile",
    )
    .expect("edit projectile reference");
    let edited_bytes = edited.write_to_bytes().expect("snapshot edited tag");
    let first_plan = platform::prepare(&loaded.source, &loaded.entries, &entry, &edited_bytes, None)
    .expect("build live poke plan");
    assert_eq!(
        first_plan.patches.len(),
        1,
        "expected one reference-handle patch"
    );
    assert!(
        first_plan.patches[0].field_path.contains("projectile"),
        "unexpected patch: {}",
        first_plan.patches[0].field_path
    );

    let (first_last, first_report) =
        platform::execute(first_plan).expect("write or verify first projectile reference");

    apply_field_edit(
        &mut edited,
        &projectile_path,
        "objects/characters/hunter/hunter_fuel_rod/projectiles/hunter_fuel_rod_bolt.projectile",
    )
    .expect("edit projectile reference a second time");
    let second_bytes = edited.write_to_bytes().expect("snapshot second edit");
    let second_plan = match platform::prepare(
        &loaded.source,
        &loaded.entries,
        &entry,
        &second_bytes,
        Some(&first_last),
    ) {
        Ok(plan) => plan,
        Err(error) => {
            platform::undo(&first_last).expect("restore first poke after second preflight failure");
            panic!("build chained live poke plan: {error}");
        }
    };
    assert_eq!(
        second_plan.patches.len(),
        1,
        "expected one chained reference-handle patch"
    );
    let (second_last, second_report) = match platform::execute(second_plan) {
        Ok(result) => result,
        Err(error) => {
            platform::undo(&first_last).expect("restore first poke after second write failure");
            panic!("write and verify second projectile reference: {error}");
        }
    };
    let undo_report = platform::undo(&second_last)
        .expect("restore and verify the projectile reference from before the chain");
    assert!(first_report.written_fields <= 1);
    assert_eq!(second_report.written_fields, 1);
    assert_eq!(undo_report.written_fields, 1);
}

#[cfg(windows)]
#[test]
#[ignore = "requires Campaign Evolved containers and the exact supported CU2 build"]
fn manual_cu2_pokes_and_undoes_loaded_string_id() {
    use std::time::Instant;

    let loaded = manual_mount_ce();
    let entry = manual_find_entry(&loaded, *b"vehi", "objects\\vehicles\\human\\warthog\\warthog");
    let baseline = read_entry(&loaded.source, &entry).expect("read warthog vehicle tag");
    let original_bytes = baseline
        .write_to_bytes()
        .expect("snapshot shipped warthog tag");
    let mut edited = TagFile::read_from_bytes(&original_bytes).expect("copy warthog vehicle tag");
    apply_field_edit(&mut edited, "unit#0/seats#79[0]/label#1", "fork_d")
        .expect("edit warthog driver seat label");

    platform::clear_runtime_cache();
    let started = Instant::now();
    let plan = platform::prepare(
        &loaded.source,
        &loaded.entries,
        &entry,
        &edited.write_to_bytes().expect("snapshot warthog tag"),
        None,
    )
    .expect("prepare warthog string-id poke");
    let preflight = started.elapsed();
    assert_eq!(plan.patches.len(), 1);
    assert_eq!(plan.byte_count(), 4);
    assert_eq!(plan.patches[0].expected, 0x0000_17d2u32.to_le_bytes());
    assert_eq!(plan.patches[0].edited, 0x0000_1677u32.to_le_bytes());

    let (first_last, first_report) =
        platform::execute(plan).expect("poke warthog driver seat label");
    let revert = platform::prepare(
        &loaded.source,
        &loaded.entries,
        &entry,
        &original_bytes,
        Some(&first_last),
    )
    .expect("prepare chained string-id revert");
    assert_eq!(revert.patches.len(), 1);
    assert_eq!(revert.patches[0].expected, 0x0000_1677u32.to_le_bytes());
    assert_eq!(revert.patches[0].edited, 0x0000_17d2u32.to_le_bytes());
    let (last, revert_report) =
        platform::execute(revert).expect("restore warthog driver seat label");
    let undo = platform::undo(&last).expect("verify chained string-id undo");
    assert_eq!(first_report.written_fields, 1);
    assert_eq!(revert_report.written_fields, 1);
    assert_eq!(undo.written_fields, 0);
    eprintln!("cold string-id preflight: {}ms", preflight.as_millis());
}

fn patch_for_test() -> PokePatch {
    PokePatch {
        address: 0,
        expected: vec![1],
        edited: vec![2],
        field_path: "a".to_owned(),
    }
}

/// The undo takes the record of the last poke to run. An undo that panicked
/// used to lose it with the thread, leaving the game patched with nothing to
/// undo it with, and left the undo marked running for good.
#[test]
fn an_undo_that_panics_keeps_the_record_and_settles() {
    let mut app = Baboon::for_test();
    app.poke.last_poke = Some(last_poke_for_test(patch_for_test(), vec![1]));
    let ctx = egui::Context::default();
    crate::app::shell::with_panicking_workers(|| app.begin_undo_last_poke(&ctx.clone()));
    assert!(app.poke.poke_undo_running);
    assert!(app.poke.last_poke.is_none(), "taken to run the undo");

    assert!(
        crate::app::shell::apply_next_worker_message(&mut app),
        "the undo answered"
    );
    assert!(!app.poke.poke_undo_running, "no longer running");
    assert!(app.poke.last_poke.is_some(), "the record came back");
    assert!(app.model.status.text().contains("tried again"), "{}", app.model.status);
}

/// Poking a second tag used to replace the only undo record, leaving the
/// first tag patched with nothing to plan against. Each tag keeps its
/// record, and Undo Last Poke works back through them newest first.
#[test]
fn each_poked_tag_keeps_its_record() {
    let mut first = last_poke_for_test(patch_for_test(), vec![1]);
    first.plan.tag_path = normalize_tag_path("objects/a");
    let mut second = last_poke_for_test(patch_for_test(), vec![2]);
    second.plan.tag_path = normalize_tag_path("objects/b");
    let mut app = Baboon::for_test();
    app.poke.record(first);
    app.poke.record(second);
    let group = u32::from_be_bytes(*b"test");
    assert!(app.poke.record_for("objects/a", group).is_some(), "the first tag's record is kept");
    assert!(app.poke.record_for("objects\\b", group).is_some());
    assert!(app.poke.record_for("objects/c", group).is_none());

    let ctx = egui::Context::default();
    crate::app::shell::with_panicking_workers(|| app.begin_undo_last_poke(&ctx.clone()));
    assert_eq!(
        app.poke.last_poke.as_ref().map(|record| record.plan.tag_path.as_str()),
        Some(normalize_tag_path("objects/a").as_str()),
        "the next undo takes the first tag"
    );
}

/// A preflight answer fills only the dialog that started it, and only
/// while that dialog still waits: a late or older answer used to turn a
/// Writing dialog back to Ready, enabling Poke a second time.
#[test]
fn a_stale_or_late_preflight_leaves_the_dialog_alone() {
    let mut app = Baboon::for_test();
    let kit = app.model.kits[0].id;
    let key = "file:objects/test".to_owned();
    let plan = last_poke_for_test(patch_for_test(), vec![1]).plan;
    app.dialogs.open(PokeDialog {
        kit,
        key: key.clone(),
        state: PokeDialogState::Scanning,
        dont_ask: false,
        preflight: 7,
    });
    app.handle_poke_preflight(kit, &key.clone(), 6, Ok(plan.clone()));
    assert!(matches!(
        app.dialogs.get::<PokeDialog>().map(|dialog| &dialog.state),
        Some(PokeDialogState::Scanning)
    ));

    app.dialogs.get_mut::<PokeDialog>().unwrap().state = PokeDialogState::Writing;
    app.handle_poke_preflight(kit, &key, 7, Ok(plan));
    assert!(matches!(
        app.dialogs.get::<PokeDialog>().map(|dialog| &dialog.state),
        Some(PokeDialogState::Writing)
    ));

    // A second Ctrl+P while the write runs keeps the writing dialog.
    app.begin_poke_current_tag(&egui::Context::default());
    assert!(matches!(
        app.dialogs.get::<PokeDialog>().map(|dialog| &dialog.state),
        Some(PokeDialogState::Writing)
    ));
    assert!(app.model.status.text().contains("already in progress"), "{}", app.model.status);
}

/// A poke whose dialog closed before the answer arrived.
///
/// The write had already landed in the game. The result was thrown away with
/// the dialog, which left the process patched, `last_poke` empty so Undo had
/// nothing to take, and the status line still whatever the dialog set when it
/// opened. The answer now updates the undo record and the status whatever the
/// window looks like; only the dialog's own state is gated on it still being
/// the one this poke belongs to.
#[test]
fn a_poke_that_lands_after_its_dialog_closed_is_still_undoable() {
    let mut app = Baboon::for_test();
    let kit = app.model.kits[0].id;
    let key = "file:objects/test".to_owned();
    let plan = last_poke_for_test(patch_for_test(), vec![1]).plan;
    app.dialogs.open(PokeDialog {
        kit,
        key: key.clone(),
        state: PokeDialogState::Ready(Box::new(plan)),
        dont_ask: false,
        preflight: 0,
    });
    app.confirm_poke(&egui::Context::default());
    assert!(app.dialogs.get::<PokeDialog>().is_some(), "the dialog is up while the write runs");

    let record = last_poke_for_test(patch_for_test(), vec![1]);
    let report = PokeReport {
        written_fields: 1,
        written_bytes: 4,
        skipped_fields: 0,
        message: "poked".to_owned(),
    };
    app.dialogs.close::<PokeDialog>();
    app.handle_poke_write(kit, &key, Ok((record, report)));

    assert!(app.poke.last_poke.is_some(), "the poke was undone by closing a window");
    assert!(app.model.status.text().contains("poked"), "{}", app.model.status);
}

/// The same for a direct poke whose tag tab has gone: the record and the
/// status are the user's only account of what happened to the process.
#[test]
fn a_direct_poke_that_lands_after_its_tab_closed_is_still_undoable() {
    let mut app = Baboon::for_test();
    let kit = app.model.kits[0].id;
    let record = last_poke_for_test(patch_for_test(), vec![1]);
    app.poke.poke_direct_running = true;

    app.handle_poke_direct(
        kit,
        "file:gone/away",
        Ok(Some((
            record,
            PokeReport {
                written_fields: 1,
                written_bytes: 4,
                skipped_fields: 0,
                message: "poked directly".to_owned(),
            },
        ))),
    );

    assert!(!app.poke.poke_direct_running, "the run flag settled");
    assert!(app.poke.last_poke.is_some(), "the record was dropped with the tab");
    assert!(
        app.model.status.text().contains("poked directly"),
        "{}",
        app.model.status,
    );
}

/// A confirmed poke that panicked left its dialog on "Writing" for good.
#[test]
fn a_poke_write_that_panics_leaves_the_dialog_with_an_error() {
    let mut app = Baboon::for_test();
    let plan = last_poke_for_test(patch_for_test(), vec![1]).plan;
    app.dialogs.open(PokeDialog {
        kit: app.model.kits[0].id,
        key: "file:objects/test".to_owned(),
        state: PokeDialogState::Ready(Box::new(plan)),
        dont_ask: false,
        preflight: 0,
    });
    let ctx = egui::Context::default();
    crate::app::shell::with_panicking_workers(|| app.confirm_poke(&ctx.clone()));
    assert!(matches!(
        app.dialogs.get::<PokeDialog>().map(|dialog| &dialog.state),
        Some(PokeDialogState::Writing)
    ));

    assert!(
        crate::app::shell::apply_next_worker_message(&mut app),
        "the write answered"
    );
    assert!(matches!(
        app.dialogs.get::<PokeDialog>().map(|dialog| &dialog.state),
        Some(PokeDialogState::Error(_))
    ));
}
