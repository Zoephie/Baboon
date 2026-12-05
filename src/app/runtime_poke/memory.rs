//! Reading the game's memory: the memory traits and checked address arithmetic.


pub(super) trait RuntimeMemory {
    fn read(&self, address: u64, length: usize) -> Result<Vec<u8>, String>;
    fn is_writable(&self, address: u64, length: usize) -> Result<bool, String>;
    fn resolve_offset(&self, encoded: u32) -> Result<u64, String>;
}

pub(super) trait RuntimeWriteMemory: RuntimeMemory {
    fn write(&self, address: u64, bytes: &[u8]) -> Result<(), String>;
}

pub(super) fn checked_add(address: u64, offset: u64) -> Result<u64, String> {
    address
        .checked_add(offset)
        .ok_or_else(|| "runtime pointer arithmetic overflow".to_owned())
}

pub(super) fn checked_index(base: u64, index: usize, stride: usize) -> Result<u64, String> {
    let offset = index
        .checked_mul(stride)
        .and_then(|value| u64::try_from(value).ok())
        .ok_or_else(|| "runtime pointer arithmetic overflow".to_owned())?;
    checked_add(base, offset)
}

/// The segment (top nibble) and byte offset of an encoded runtime offset.
///
/// The byte offset is the whole encoded value times four, segment bits
/// included, so `0x1000_0003` is segment 1 plus `0x4000_000C`. That is not a
/// missed mask: the game's segment bases are pre-biased to cancel the segment
/// bits, which the live address in this module's tests bears out.
pub(super) fn encoded_offset_parts(encoded: u32) -> Result<(usize, u64), String> {
    if encoded == u32::MAX {
        return Err("null encoded runtime offset".to_owned());
    }
    Ok((
        (encoded >> 28) as usize,
        u64::from(encoded)
            .checked_mul(4)
            .ok_or_else(|| "runtime pointer arithmetic overflow".to_owned())?,
    ))
}

/// The little-endian `u16` at `at` in `bytes`. Callers check the length
/// first; a short slice panics, as indexing it would.
pub(super) fn le_u16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().expect("two bytes"))
}

/// The little-endian `u32` at `at` in `bytes`; see [`le_u16`].
pub(super) fn le_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

/// The little-endian `u64` at `at` in `bytes`; see [`le_u16`].
pub(super) fn le_u64(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"))
}

pub(super) fn read_u32(memory: &dyn RuntimeMemory, address: u64) -> Result<u32, String> {
    let bytes = memory.read(address, 4)?;
    Ok(u32::from_le_bytes(
        bytes.try_into().expect("four bytes requested"),
    ))
}

pub(super) fn read_u64(memory: &dyn RuntimeMemory, address: u64) -> Result<u64, String> {
    let bytes = memory.read(address, 8)?;
    Ok(u64::from_le_bytes(
        bytes.try_into().expect("eight bytes requested"),
    ))
}
