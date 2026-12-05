//! The Windows platform: driving a poke against the live game process.

use super::*;
use sha2::{Digest, Sha256};
use std::ffi::c_void;
use std::fs::File;
use std::io::Read;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use windows::Win32::Foundation::{ERROR_BAD_LENGTH, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, PROCESSENTRY32W,
    Process32FirstW, Process32NextW, TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32,
    TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY,
    PAGE_GUARD, PAGE_NOACCESS, PAGE_READWRITE, PAGE_WRITECOPY, VirtualQueryEx,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_OPERATION,
    PROCESS_VM_READ, PROCESS_VM_WRITE,
};

/// A remote address as the pointer type the memory calls take. It is
/// never dereferenced here, but a plain cast to a narrower pointer would
/// silently truncate it and name some other address in the game.
pub(super) fn remote_pointer(address: u64) -> Result<*const c_void, String> {
    usize::try_from(address)
        .map(|address| address as *const c_void)
        .map_err(|_| "runtime address does not fit this build's pointers".to_owned())
}

/// A handle this module opened, closed once when dropped: the `windows`
/// crate's own owner, in place of a hand-written `unsafe` `Drop`.
type OwnedHandle = windows::core::Owned<HANDLE>;

pub(super) struct ProcessMemory {
    handle: OwnedHandle,
    identity: RuntimeIdentity,
    profile: RuntimeBuildProfile,
    segment_table: u64,
}

/// Shared rather than cloned out: the index holds up to 65,536 tags, each
/// with its own path, and a preflight only reads it.
static RUNTIME_INDEX_CACHE: OnceLock<Mutex<Option<Arc<RuntimeTagIndex>>>> = OnceLock::new();
static VERIFIED_PROCESS_CACHE: OnceLock<Mutex<Option<VerifiedProcess>>> = OnceLock::new();
/// The last string-id index read, with the process it was read from; see
/// [`runtime_string_id_index`].
static STRING_ID_INDEX_CACHE: OnceLock<Mutex<Option<StringIdCacheEntry>>> = OnceLock::new();

/// A string-id index, and the process it was read from.
type StringIdCacheEntry = (RuntimeIdentity, Arc<RuntimeStringIdIndex>);

fn string_id_cache() -> &'static Mutex<Option<StringIdCacheEntry>> {
    STRING_ID_INDEX_CACHE.get_or_init(|| Mutex::new(None))
}

/// A process whose two binaries have already been hashed, so a repeat
/// attach can skip re-hashing 245 MiB. The profile is cached alongside the
/// identity because it is the result of that hashing.
#[derive(Clone, Copy)]
struct VerifiedProcess {
    process_id: u32,
    creation_time: u64,
    module_base: u64,
    profile: RuntimeBuildProfile,
}

fn index_cache() -> &'static Mutex<Option<Arc<RuntimeTagIndex>>> {
    RUNTIME_INDEX_CACHE.get_or_init(|| Mutex::new(None))
}

fn cache_guard() -> std::sync::MutexGuard<'static, Option<Arc<RuntimeTagIndex>>> {
    index_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn verified_process_cache() -> &'static Mutex<Option<VerifiedProcess>> {
    VERIFIED_PROCESS_CACHE.get_or_init(|| Mutex::new(None))
}

fn verified_profile(
    process_id: u32,
    creation_time: u64,
    module_base: u64,
) -> Option<RuntimeBuildProfile> {
    verified_process_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .filter(|verified| {
            verified.process_id == process_id
                && verified.creation_time == creation_time
                && verified.module_base == module_base
        })
        .map(|verified| verified.profile)
}

fn store_verified_process(
    process_id: u32,
    creation_time: u64,
    module_base: u64,
    profile: RuntimeBuildProfile,
) {
    *verified_process_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(VerifiedProcess {
        process_id,
        creation_time,
        module_base,
        profile,
    });
}

fn cached_index(identity: &RuntimeIdentity) -> Option<Arc<RuntimeTagIndex>> {
    cache_guard()
        .as_ref()
        .filter(|index| index.identity == *identity)
        .cloned()
}

fn cached_identity_matches(identity: &RuntimeIdentity) -> bool {
    cache_guard()
        .as_ref()
        .is_some_and(|index| index.identity == *identity)
}

fn store_cached_index(index: Arc<RuntimeTagIndex>) {
    *cache_guard() = Some(index);
}

fn clear_cached_index() {
    *cache_guard() = None;
}

pub(super) fn clear_runtime_cache() {
    clear_cached_index();
    *string_id_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

impl RuntimeMemory for ProcessMemory {
    fn read(&self, address: u64, length: usize) -> Result<Vec<u8>, String> {
        if length == 0 {
            return Ok(Vec::new());
        }
        self.query_region(address, length, false)?;
        let source = remote_pointer(address)?;
        let mut bytes = vec![0u8; length];
        let mut read = 0usize;
        // SAFETY: the destination is `bytes`, an owned buffer of exactly
        // `length` bytes; the source address is in the other process and
        // never dereferenced here. `read` is a live local.
        unsafe {
            ReadProcessMemory(
                *self.handle,
                source,
                bytes.as_mut_ptr().cast(),
                length,
                Some(&mut read),
            )
            .map_err(|error| format!("could not read game memory: {error}"))?;
        }
        if read != length {
            return Err("short read from game memory".to_owned());
        }
        Ok(bytes)
    }

    fn is_writable(&self, address: u64, length: usize) -> Result<bool, String> {
        // A committed page that is merely read-only is an answer, not a
        // failure: the callers name the field it belongs to.
        match self.query_region(address, length, true) {
            Ok(()) => Ok(true),
            Err(error) if error == DESTINATION_NOT_WRITABLE => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn resolve_offset(&self, encoded: u32) -> Result<u64, String> {
        let (segment, byte_offset) = encoded_offset_parts(encoded)?;
        let segment_entry = checked_index(self.segment_table, segment, 8)?;
        let base = read_u64(self, segment_entry)?;
        if base == 0 {
            return Err("runtime segment is not loaded".to_owned());
        }
        checked_add(base, byte_offset)
    }
}

/// What `query_region` reports for a committed page that cannot be
/// written, so `is_writable` can tell it from a page that cannot be read.
const DESTINATION_NOT_WRITABLE: &str = "runtime destination is not writable";

impl ProcessMemory {
    /// The committed region that holds `address`, and where it ends.
    fn committed_region(&self, address: u64) -> Result<(MEMORY_BASIC_INFORMATION, u64), String> {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        let queried = remote_pointer(address)?;
        // SAFETY: `info` is a live local of the size passed, as the
        // call requires; the queried address is only an input.
        let returned = unsafe {
            VirtualQueryEx(
                *self.handle,
                Some(queried),
                &mut info,
                size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if returned == 0 || info.State != MEM_COMMIT {
            return Err("runtime pointer references uncommitted memory".to_owned());
        }
        let base = info.BaseAddress as usize as u64;
        let region_end = checked_add(base, info.RegionSize as u64)?;
        if region_end <= address {
            return Err("invalid runtime memory region".to_owned());
        }
        Ok((info, region_end))
    }

    fn query_region(&self, address: u64, length: usize, write: bool) -> Result<(), String> {
        let end = checked_add(address, length as u64)?;
        let mut cursor = address;
        while cursor < end {
            let (info, region_end) = self.committed_region(cursor)?;
            let protection = info.Protect;
            if protection.contains(PAGE_GUARD) || protection.contains(PAGE_NOACCESS) {
                return Err("runtime pointer references inaccessible memory".to_owned());
            }
            if write
                && ![
                    PAGE_READWRITE,
                    PAGE_WRITECOPY,
                    PAGE_EXECUTE_READWRITE,
                    PAGE_EXECUTE_WRITECOPY,
                ]
                .iter()
                .any(|allowed| protection.contains(*allowed))
            {
                return Err(DESTINATION_NOT_WRITABLE.to_owned());
            }
            cursor = region_end.min(end);
        }
        Ok(())
    }
}

impl RuntimeWriteMemory for ProcessMemory {
    fn write(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
        self.query_region(address, bytes.len(), true)?;
        let destination = remote_pointer(address)?;
        let mut written = 0usize;
        // SAFETY: the source is `bytes`, readable for its own length,
        // which is the length passed; the destination is in the other
        // process. `written` is a live local.
        unsafe {
            WriteProcessMemory(
                *self.handle,
                destination,
                bytes.as_ptr().cast(),
                bytes.len(),
                Some(&mut written),
            )
            .map_err(|error| format!("could not write game memory: {error}"))?;
        }
        if written != bytes.len() {
            return Err("short write to game memory".to_owned());
        }
        Ok(())
    }
}

#[derive(Clone)]
struct ModuleInfo {
    name: String,
    path: PathBuf,
    base: u64,
    size: usize,
}

fn wide_string(value: &[u16]) -> String {
    let end = value
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(value.len());
    String::from_utf16_lossy(&value[..end])
}

fn process_ids() -> Result<Vec<u32>, String> {
    // SAFETY: no pointers are passed; the returned handle is new and owned
    // by `OwnedHandle` alone, which closes it.
    let snapshot: OwnedHandle = unsafe {
        OwnedHandle::new(
            CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
                .map_err(|error| format!("could not enumerate processes: {error}"))?,
        )
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut ids = Vec::new();
    // SAFETY (both calls below): `entry` is a live local with `dwSize`
    // set to its size, as Toolhelp requires, and `snapshot` is open.
    if unsafe { Process32FirstW(*snapshot, &mut entry) }.is_ok() {
        loop {
            if wide_string(&entry.szExeFile).eq_ignore_ascii_case(PROCESS_NAME) {
                ids.push(entry.th32ProcessID);
            }
            if unsafe { Process32NextW(*snapshot, &mut entry) }.is_err() {
                break;
            }
        }
    }
    Ok(ids)
}

fn modules(process_id: u32) -> Result<Vec<ModuleInfo>, String> {
    // Toolhelp documents that a module snapshot fails with
    // ERROR_BAD_LENGTH while the target is loading or unloading modules,
    // and that the caller should try again. A mission load does exactly
    // that, and it is when a poke is most likely.
    const ATTEMPTS: u32 = 5;
    let mut attempt = 1;
    let snapshot = loop {
        // SAFETY: no pointers are passed; a returned handle is new and
        // owned by `OwnedHandle` alone, which closes it.
        let result = unsafe {
            CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, process_id)
                .map(|handle| OwnedHandle::new(handle))
        };
        match result {
            Ok(handle) => break handle,
            Err(error)
                if error.code() == ERROR_BAD_LENGTH.to_hresult() && attempt < ATTEMPTS =>
            {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(error) => return Err(format!("could not enumerate game modules: {error}")),
        }
    };
    let mut entry = MODULEENTRY32W {
        dwSize: size_of::<MODULEENTRY32W>() as u32,
        ..Default::default()
    };
    let mut modules = Vec::new();
    // SAFETY (both calls below): `entry` is a live local with `dwSize`
    // set to its size, as Toolhelp requires, and `snapshot` is open.
    if unsafe { Module32FirstW(*snapshot, &mut entry) }.is_ok() {
        loop {
            modules.push(ModuleInfo {
                name: wide_string(&entry.szModule),
                path: PathBuf::from(wide_string(&entry.szExePath)),
                base: entry.modBaseAddr as usize as u64,
                size: entry.modBaseSize as usize,
            });
            if unsafe { Module32NextW(*snapshot, &mut entry) }.is_err() {
                break;
            }
        }
    }
    Ok(modules)
}

fn sha256(path: &Path) -> Result<String, String> {
    let mut file = File::open(path)
        .map_err(|error| format!("could not open {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    // On the heap: a worker thread's default stack is 2 MiB, and an
    // overflow there aborts the app where no panic handler can catch it.
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|error| format!("could not hash {}: {error}", path.display()))?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:X}", hasher.finalize()))
}

fn creation_time(handle: HANDLE) -> Result<u64, String> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: every out-parameter is a live local `FILETIME`, and the
    // handle is open for the duration of the call.
    unsafe {
        GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)
            .map_err(|error| format!("could not identify game process: {error}"))?;
    }
    Ok((u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime))
}

fn attach(write: bool) -> Result<(ProcessMemory, ModuleInfo), String> {
    let ids = process_ids()?;
    let process_id = match ids.as_slice() {
        [] => return Err("game not running".to_owned()),
        [only] => *only,
        _ => return Err("multiple matching game processes are running".to_owned()),
    };
    let modules = modules(process_id)?;
    modules
        .iter()
        .find(|module| module.name.eq_ignore_ascii_case(PROCESS_NAME))
        .ok_or_else(|| "game executable module is missing".to_owned())?;
    let dll = modules
        .iter()
        .find(|module| module.name.eq_ignore_ascii_case(TAG_DLL_NAME))
        .cloned()
        .ok_or_else(|| "load a mission first (tag module is not loaded)".to_owned())?;
    let mut rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ;
    if write {
        rights |= PROCESS_VM_WRITE | PROCESS_VM_OPERATION;
    }
    // SAFETY: no pointers are passed; the returned handle is new and owned
    // by `OwnedHandle` alone, which closes it.
    let handle: OwnedHandle = unsafe {
        OwnedHandle::new(
            OpenProcess(rights, false, process_id)
                .map_err(|error| format!("could not open game process: {error}"))?,
        )
    };
    let creation_time = creation_time(*handle)?;
    let profile = match verified_profile(process_id, creation_time, dll.base) {
        Some(profile) => profile,
        None => {
            clear_cached_index();
            // Only the tag module picks the profile (see `PROFILES`), so
            // the host executable is not hashed.
            let dll_sha256 = sha256(&dll.path)?;
            println!("Tag module SHA256: {}", dll_sha256);
            let profile = *PROFILES
                .iter()
                .find(|profile| {
                    profile.dll_sha256 == dll_sha256
                })
                .ok_or_else(|| {
                    "Unsupported game build, please check you have the latest game and Baboon version."
                        .to_owned()
                })?;

            println!("Profile selected: {}", profile.label);
            store_verified_process(process_id, creation_time, dll.base, profile);
            profile
        }
    };
    let table_pointer = checked_add(dll.base, profile.tag_table_pointer_rva)?;
    if profile.rvas().iter().any(|rva| *rva >= dll.size as u64) {
        return Err("unsupported tag module layout".to_owned());
    }
    let provisional = ProcessMemory {
        handle,
        identity: RuntimeIdentity {
            process_id,
            creation_time,
            module_base: dll.base,
            tag_table: 0,
        },
        profile,
        segment_table: checked_add(dll.base, profile.segment_table_rva)?,
    };
    let tag_table = read_u64(&provisional, table_pointer)?;
    if tag_table == 0 {
        return Err("load a mission first (tag table is empty)".to_owned());
    }
    let mut memory = provisional;
    memory.identity.tag_table = tag_table;
    if !cached_identity_matches(&memory.identity) {
        clear_cached_index();
    }
    Ok((memory, dll))
}

fn read_c_string(memory: &ProcessMemory, address: u64) -> Result<String, String> {
    if address == 0 {
        return Err("runtime tag has a null name".to_owned());
    }
    let mut bytes = Vec::new();
    let mut cursor = address;
    while bytes.len() < MAX_RUNTIME_NAME {
        // Never ask past the end of the region: a name that ends within
        // one chunk of it is readable, the bytes after it may not be.
        let (_, region_end) = memory.committed_region(cursor)?;
        let available = usize::try_from(region_end - cursor).unwrap_or(usize::MAX);
        let chunk = memory.read(cursor, available.min(64))?;
        if let Some(end) = chunk.iter().position(|&byte| byte == 0) {
            bytes.extend_from_slice(&chunk[..end]);
            return String::from_utf8(bytes)
                .map_err(|_| "runtime tag name is not UTF-8".to_owned());
        }
        bytes.extend_from_slice(&chunk);
        cursor = checked_add(cursor, chunk.len() as u64)?;
    }
    Err("runtime tag name is not terminated".to_owned())
}

fn discover_index(memory: &ProcessMemory) -> Result<RuntimeTagIndex, String> {
    let object = memory.identity.tag_table;
    let element_size = read_u32(memory, checked_add(object, 0x20)?)? as usize;
    let maximum = read_u32(memory, checked_add(object, 0x2c)?)? as usize;
    let high_water = read_u32(memory, checked_add(object, 0x44)?)? as usize;
    let used = read_u32(memory, checked_add(object, 0x48)?)? as usize;
    let entries = read_u64(memory, checked_add(object, 0x50)?)?;
    let bitset = read_u64(memory, checked_add(object, 0x58)?)?;
    if element_size != TAG_ENTRY_SIZE
        || maximum == 0
        || maximum > MAX_RUNTIME_TAGS
        || high_water > maximum
        || used > high_water
        || entries == 0
        || bitset == 0
    {
        return Err("unsupported live tag-table layout".to_owned());
    }
    let bits = memory.read(bitset, high_water.div_ceil(8))?;
    let entries_length = high_water
        .checked_mul(TAG_ENTRY_SIZE)
        .ok_or_else(|| "runtime tag-table size overflow".to_owned())?;
    let entry_bytes = memory.read(entries, entries_length)?;
    struct PendingTag {
        index: usize,
        salt: u16,
        group_tag: u32,
        name_pointer: u64,
        entry_address: u64,
    }

    let mut pending = Vec::with_capacity(used);
    for index in 0..high_water {
        if bits[index / 8] & (1 << (index % 8)) == 0 {
            continue;
        }
        let entry = checked_index(entries, index, TAG_ENTRY_SIZE)?;
        let entry_offset = index * TAG_ENTRY_SIZE;
        let bytes = &entry_bytes[entry_offset..entry_offset + TAG_ENTRY_SIZE];
        let group_offset = TAG_ENTRY_GROUP_OFFSET as usize;
        let name_offset = TAG_ENTRY_NAME_OFFSET as usize;
        let salt = u16::from_le_bytes(bytes[0..2].try_into().unwrap());
        let group_tag =
            u32::from_le_bytes(bytes[group_offset..group_offset + 4].try_into().unwrap());
        let name_pointer =
            u64::from_le_bytes(bytes[name_offset..name_offset + 8].try_into().unwrap());
        pending.push(PendingTag {
            index,
            salt,
            group_tag,
            name_pointer,
            entry_address: entry,
        });
    }
    let pointers: Vec<u64> = pending.iter().map(|tag| tag.name_pointer).collect();
    // The last name usually sits near the end of its allocation, so the
    // pool stops where the region holding it does rather than reading
    // into memory that may not be committed.
    let pool_limit = pointers
        .iter()
        .copied()
        .max()
        .filter(|&maximum| maximum != 0)
        .and_then(|maximum| memory.committed_region(maximum).ok())
        .map_or(u64::MAX, |(_, region_end)| region_end);
    let name_pool = match runtime_name_pool_bounds(&pointers, pool_limit)? {
        Some((start, length)) => match memory.read(start, length) {
            Ok(bytes) => Some((start, bytes)),
            Err(error) => {
                eprintln!(
                    "Runtime tag-name pool is unreadable ({error}); reading names one at a time"
                );
                None
            }
        },
        None => None,
    };
    let mut tags = Vec::with_capacity(used);
    for pending in pending {
        // A name the pool cannot hold whole (one that runs past its
        // region) is read on its own instead.
        let pooled = name_pool.as_ref().and_then(|(start, bytes)| {
            runtime_name_from_pool(*start, bytes, pending.name_pointer).ok()
        });
        let path = match pooled {
            Some(path) => path,
            None => read_c_string(memory, pending.name_pointer)?,
        };
        let handle = (u32::from(pending.salt) << 16) | pending.index as u32;
        tags.push(RuntimeTag {
            path,
            group_tag: pending.group_tag,
            handle,
            entry_address: pending.entry_address,
            name_pointer: pending.name_pointer,
            root_descriptor: checked_add(pending.entry_address, TAG_ENTRY_ROOT_OFFSET)?,
        });
    }
    if tags.len() != used {
        return Err("live tag-table allocation map is inconsistent".to_owned());
    }
    Ok(RuntimeTagIndex::new(memory.identity.clone(), tags))
}

fn validate_baseline_sample(
    memory: &ProcessMemory,
    index: &RuntimeTagIndex,
    tag: &RuntimeTag,
    baseline: &TagFile,
) -> Result<bool, String> {
    let root = baseline.root();
    let live_root = root_data_address(memory, tag, root.size())?;
    let mut compared = 0usize;
    probe_inline_scalars(memory, root, live_root, "", &mut compared)?;
    if index.find(&tag.path, tag.group_tag)?.entry_address != tag.entry_address {
        return Err("runtime tag index changed during discovery".to_owned());
    }
    Ok(compared > 0)
}

fn validate_discovery(
    memory: &ProcessMemory,
    index: &RuntimeTagIndex,
    source: &TagSource,
    entries: &[TagEntry],
    current_path: &str,
    current_group: u32,
    current_baseline: &TagFile,
) -> Result<(), String> {
    let current = index.find(current_path, current_group)?;
    let mut groups = HashSet::new();
    let mut validated = 0usize;
    if validate_baseline_sample(memory, index, current, current_baseline)? {
        groups.insert(current_group);
        validated += 1;
    }
    for entry in entries {
        if validated >= 3 || groups.contains(&entry.group_tag) {
            continue;
        }
        if entry.group_tag == current_group
            && normalize_tag_path(&entry.display_path) == normalize_tag_path(current_path)
        {
            continue;
        }
        let Ok(live) = index.find(&entry.display_path, entry.group_tag) else {
            continue;
        };
        let Ok(baseline) = read_entry(source, entry) else {
            continue;
        };
        // Another tag only corroborates the index. One that is resident
        // but unpopulated, or changed at runtime, fails to corroborate it;
        // it must not block poking this tag.
        if let Ok(true) = validate_baseline_sample(memory, index, live, &baseline) {
            groups.insert(entry.group_tag);
            validated += 1;
        }
    }
    if validated < 3 {
        return Err(
            "load a mission first (not enough known tag groups passed the discovery probe)"
                .to_owned(),
        );
    }
    Ok(())
}

/// The string-id index for the registry as it is now: the one read last
/// while the registry has not moved, else a fresh read. A fresh read is
/// the 23 MB mapping table, up to 26 MB of names and the pointer table,
/// across processes, which every Ctrl+P used to pay.
fn runtime_string_id_index(
    memory: &ProcessMemory,
) -> Result<Arc<RuntimeStringIdIndex>, String> {
    let registry = read_string_id_registry(memory)?;
    let mut cache = string_id_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((identity, index)) = cache.as_ref()
        && *identity == memory.identity
        && index.registry.as_ref() == Some(&registry)
    {
        return Ok(Arc::clone(index));
    }
    let index = Arc::new(build_runtime_string_id_index(memory, registry)?);
    *cache = Some((memory.identity.clone(), Arc::clone(&index)));
    Ok(index)
}

/// The registry's addresses and counters, checked for sanity. Cheap: five
/// small reads.
fn read_string_id_registry(memory: &ProcessMemory) -> Result<StringIdRegistry, String> {
    let address = |rva| checked_add(memory.identity.module_base, rva);
    let storage_address = read_u64(memory, address(memory.profile.string_id_storage_rva)?)?;
    let storage_used =
        read_u32(memory, address(memory.profile.string_id_storage_used_rva)?)? as usize;
    let strings_address = read_u64(memory, address(memory.profile.string_id_strings_rva)?)?;
    let count = read_u32(memory, address(memory.profile.string_id_count_rva)?)? as usize;
    let table_address = read_u64(memory, address(memory.profile.string_id_mapping_table_rva)?)?;
    if storage_address == 0 || strings_address == 0 || table_address == 0 || count == 0 {
        return Err("runtime string id registry is not initialized".to_owned());
    }
    if storage_used == 0 || storage_used > STRING_ID_STORAGE_CAPACITY {
        return Err("runtime string id name storage has an invalid size".to_owned());
    }
    if !(STRING_ID_BUILTIN_COUNT..=STRING_ID_MAX_ENTRIES).contains(&count) {
        return Err(
            "runtime string id registry count is outside the supported range".to_owned(),
        );
    }
    Ok(StringIdRegistry {
        table_address,
        storage_address,
        strings_address,
        count,
        storage_used,
    })
}

fn build_runtime_string_id_index(
    memory: &ProcessMemory,
    registry: StringIdRegistry,
) -> Result<RuntimeStringIdIndex, String> {
    let address = |rva| checked_add(memory.identity.module_base, rva);
    let StringIdRegistry {
        table_address,
        storage_address,
        strings_address,
        count,
        storage_used,
    } = registry;

    let header = memory.read(table_address, STRING_ID_TABLE_HEADER_SIZE)?;
    let bucket_count = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
    let max_entries = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
    let value_size = u64::from_le_bytes(header[8..16].try_into().unwrap()) as usize;
    if bucket_count != STRING_ID_BUCKET_COUNT
        || max_entries != STRING_ID_MAX_ENTRIES
        || value_size != STRING_ID_VALUE_SIZE
    {
        return Err("unsupported runtime string id mapping-table layout".to_owned());
    }
    let allocation_size = STRING_ID_TABLE_HEADER_SIZE
        .checked_add(
            bucket_count
                .checked_mul(8)
                .ok_or_else(|| "runtime string id table size overflow".to_owned())?,
        )
        .and_then(|size| {
            max_entries
                .checked_mul(STRING_ID_NODE_SIZE)
                .and_then(|nodes| size.checked_add(nodes))
        })
        .ok_or_else(|| "runtime string id table size overflow".to_owned())?;
    let table = memory.read(table_address, allocation_size)?;
    let storage = memory.read(storage_address, storage_used)?;
    let mut index = parse_runtime_string_id_table(table_address, &table, &storage, count)?;
    index.registry = Some(registry);

    let strings_size = count
        .checked_mul(8)
        .ok_or_else(|| "runtime string id pointer table size overflow".to_owned())?;
    let strings = memory.read(strings_address, strings_size)?;
    let builtins_address = address(memory.profile.string_id_builtin_table_rva)?;
    let builtins = memory.read(
        builtins_address,
        STRING_ID_BUILTIN_COUNT
            .checked_mul(16)
            .ok_or_else(|| "runtime built-in string id table size overflow".to_owned())?,
    )?;
    for registration_index in 0..count {
        let pointer_offset = registration_index * 8;
        let name_pointer = u64::from_le_bytes(
            strings[pointer_offset..pointer_offset + 8]
                .try_into()
                .unwrap(),
        );
        let storage_offset =
            u32::try_from(name_pointer.checked_sub(storage_address).ok_or_else(|| {
                "runtime string id pointer precedes the name storage".to_owned()
            })?)
            .map_err(|_| "runtime string id pointer is outside the name storage".to_owned())?;
        let name = string_id_storage_name(&storage, storage_offset)?;
        let expected = if registration_index < STRING_ID_BUILTIN_COUNT {
            let offset = registration_index * 16;
            u32::from_le_bytes(builtins[offset..offset + 4].try_into().unwrap())
        } else {
            STRING_ID_SET_ZERO_BUILTIN_COUNT
                .checked_add(
                    u32::try_from(registration_index - STRING_ID_BUILTIN_COUNT)
                        .map_err(|_| "dynamic string id index overflow".to_owned())?,
                )
                .ok_or_else(|| "dynamic string id index overflow".to_owned())?
        };
        let normalized = normalize_string_id_bytes(name)?.unwrap_or_default();
        if index.by_name.get(&normalized) != Some(&expected) {
            let normalized = String::from_utf8_lossy(&normalized);
            return Err(format!(
                "runtime string id registration cross-check failed at index {registration_index} ({normalized})"
            ));
        }
    }
    Ok(index)
}

pub(super) fn prepare(
    source: &TagSource,
    entries: &[TagEntry],
    entry: &TagEntry,
    edited_bytes: &[u8],
    prior: Option<&LastPoke>,
) -> Result<PokePlan, String> {
    let baseline = read_entry(source, entry)
        .map_err(|error| format!("could not read shipped tag: {error:#}"))?;
    let edited = TagFile::read_from_bytes(edited_bytes)
        .map_err(|error| format!("could not snapshot edited tag: {error}"))?;
    if baseline.header.group_tag != edited.header.group_tag
        || edited.header.group_tag != entry.group_tag
    {
        return Err("edited tag group does not match the shipped tag".to_owned());
    }
    validate_poke_structure(baseline.root(), edited.root(), "")?;
    let (memory, _) = attach(false)?;
    let string_ids = || runtime_string_id_index(&memory);
    if let Some(index) = cached_index(&memory.identity) {
        match compile_plan(
            &memory,
            memory.profile,
            &index,
            &string_ids,
            PokeEdit {
                baseline: &baseline,
                edited: &edited,
                tag_path: &entry.display_path,
                group_tag: entry.group_tag,
            },
            prior,
        ) {
            Ok(plan) => return Ok(plan),
            Err(error) if should_refresh_runtime_index(&error) => {
                clear_cached_index();
            }
            Err(error) => return Err(error),
        }
    }
    let index = Arc::new(discover_index(&memory)?);
    validate_discovery(
        &memory,
        &index,
        source,
        entries,
        &entry.display_path,
        entry.group_tag,
        &baseline,
    )?;
    store_cached_index(Arc::clone(&index));
    compile_plan(
        &memory,
        memory.profile,
        &index,
        &string_ids,
        PokeEdit {
            baseline: &baseline,
            edited: &edited,
            tag_path: &entry.display_path,
            group_tag: entry.group_tag,
        },
        prior,
    )
}

fn validate_identity(memory: &ProcessMemory, plan: &PokePlan) -> Result<(), String> {
    if memory.identity != plan.identity {
        return Err("game process or tag table changed; run preflight again".to_owned());
    }
    let tag = RuntimeTag {
        path: plan.tag_path.clone(),
        group_tag: plan.group_tag,
        handle: plan.tag_handle,
        entry_address: plan.tag_entry_address,
        name_pointer: plan.tag_name_pointer,
        root_descriptor: checked_add(plan.tag_entry_address, TAG_ENTRY_ROOT_OFFSET)?,
    };
    if validate_runtime_tag_entry(memory, &tag).is_err()
        || root_data_address(memory, &tag, 1)? != plan.root_address
    {
        return Err("live tag allocation changed; run preflight again".to_owned());
    }
    // A registry that cannot be read now is not the one the plan used.
    let registry = plan
        .string_id_registry
        .as_ref()
        .and_then(|_| read_string_id_registry(memory).ok());
    validate_plan_targets(memory, plan, registry.as_ref())
}

pub(super) fn execute(plan: PokePlan) -> Result<(LastPoke, PokeReport), String> {
    let (memory, _) = attach(true)?;
    validate_identity(&memory, &plan)?;
    let (mut originals, report) = apply_transaction(&memory, &plan.patches)?;
    for (original, chain_original) in originals.iter_mut().zip(&plan.chain_originals) {
        if let Some(chain_original) = chain_original {
            original.clone_from(chain_original);
        }
    }
    Ok((LastPoke { plan, originals }, report))
}

pub(super) fn undo(last: &LastPoke) -> Result<PokeReport, String> {
    let (memory, _) = attach(true)?;
    validate_identity(&memory, &last.plan)?;
    undo_transaction(&memory, &last.plan.patches, &last.originals)
}

/// Memory access to this very process, for exercising the real read,
/// write and protection checks on buffers a test controls. It addresses
/// no game, so the profile and tag table are placeholders never read.
#[cfg(test)]
pub(super) fn current_process_memory() -> Result<ProcessMemory, String> {
    use windows::Win32::System::Threading::GetCurrentProcessId;
    // SAFETY: no pointers are passed; the returned handle is new and owned
    // by `OwnedHandle` alone, which closes it.
    let (process_id, handle) = unsafe {
        let process_id = GetCurrentProcessId();
        let handle = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION
                | PROCESS_VM_READ
                | PROCESS_VM_WRITE
                | PROCESS_VM_OPERATION,
            false,
            process_id,
        )
        .map_err(|error| format!("could not open this process: {error}"))?;
        (process_id, OwnedHandle::new(handle))
    };
    Ok(ProcessMemory {
        handle,
        identity: RuntimeIdentity {
            process_id,
            creation_time: 0,
            module_base: 0,
            tag_table: 0,
        },
        profile: CU2_PROFILE,
        segment_table: 0,
    })
}

#[cfg(test)]
pub(super) fn manual_read_only_discovery() -> Result<usize, String> {
    let (memory, _) = attach(false)?;
    discover_index(&memory).map(|index| index.tags.len())
}

#[cfg(test)]
pub(super) fn manual_read_only_string_id_index_diagnostic() -> Result<String, String> {
    let (memory, _) = attach(false)?;
    let index = runtime_string_id_index(&memory)?;
    let warthog = index.resolve("warthog_d")?;
    let fork = index.resolve("fork_d")?;
    let empty = match index.by_name.get(b"".as_slice()) {
        Some(id) => format!("0x{id:08X}"),
        None => "not registered".to_owned(),
    };
    Ok(format!(
        "{} registered string ids; warthog_d=0x{warthog:08X}; fork_d=0x{fork:08X}; empty name {empty}; all {} built-ins cross-checked",
        index.by_name.len(),
        STRING_ID_BUILTIN_COUNT
    ))
}

#[cfg(test)]
pub(super) fn manual_read_only_root_diagnostic(path: &str) -> Result<String, String> {
    let (memory, _) = attach(false)?;
    let index = match cached_index(&memory.identity) {
        Some(index) => index,
        None => {
            let index = Arc::new(discover_index(&memory)?);
            store_cached_index(Arc::clone(&index));
            index
        }
    };
    let normalized = normalize_tag_path(path);
    let tag = index
        .tags
        .iter()
        .find(|tag| normalize_tag_path(&tag.path) == normalized)
        .ok_or_else(|| "tag is not loaded".to_owned())?;
    let descriptor = memory.read(tag.root_descriptor, 12)?;
    let count = u32::from_le_bytes(descriptor[0..4].try_into().unwrap());
    let data = u32::from_le_bytes(descriptor[4..8].try_into().unwrap());
    let definition = u32::from_le_bytes(descriptor[8..12].try_into().unwrap());
    let describe = |encoded: u32| -> Result<String, String> {
        let (segment, byte_offset) = encoded_offset_parts(encoded)?;
        let segment_entry = checked_index(memory.segment_table, segment, 8)?;
        let base = read_u64(&memory, segment_entry)?;
        let resolved = checked_add(base, byte_offset)?;
        let readable = memory
            .read(resolved, 1)
            .map(|bytes| format!("yes ({:02X})", bytes[0]))
            .unwrap_or_else(|error| format!("no ({error})"));
        Ok(format!(
            "encoded=0x{encoded:08X} segment={segment} base=0x{base:X} byte_offset=0x{byte_offset:X} resolved=0x{resolved:X} readable={readable}"
        ))
    };
    Ok(format!(
        "entry=0x{:X} descriptor=0x{:X} count={count}\ndata: {}\ndefinition: {}",
        tag.entry_address,
        tag.root_descriptor,
        describe(data)?,
        describe(definition)?
    ))
}

#[cfg(test)]
pub(super) fn manual_read_only_cache_diagnostic() -> Result<String, String> {
    use std::time::Instant;

    clear_cached_index();
    let cold_started = Instant::now();
    let (memory, _) = attach(false)?;
    let index = discover_index(&memory)?;
    let count = index.tags.len();
    store_cached_index(Arc::new(index));
    let cold = cold_started.elapsed();

    clear_runtime_cache();
    let reopened_started = Instant::now();
    let (memory, _) = attach(false)?;
    let reopened_index = discover_index(&memory)?;
    if reopened_index.tags.len() != count {
        return Err("runtime index changed while testing source reopen".to_owned());
    }
    store_cached_index(Arc::new(reopened_index));
    let reopened = reopened_started.elapsed();

    let warm_started = Instant::now();
    let (memory, _) = attach(false)?;
    cached_index(&memory.identity)
        .ok_or_else(|| "runtime address cache was not reused".to_owned())?;
    let warm = warm_started.elapsed();
    Ok(format!(
        "{count} tags; cold={}ms reopened={}ms warm={}ms",
        cold.as_millis(),
        reopened.as_millis(),
        warm.as_millis()
    ))
}
