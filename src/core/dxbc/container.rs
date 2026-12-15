//! The DXBC container: a 32-byte header (magic, a 16-byte checksum, a
//! version word, the total size and the chunk count), a table of chunk
//! offsets, and the chunks (`RDEF`, `ISGN`, `OSGN`, `SHEX`/`SHDR`, `STAT`).
//!
//! The checksum is MD5's compression function run with the container's own
//! padding rule over everything after the first 20 bytes. It is the identity
//! of a blob (research 6 section 4): a container found in an executable is
//! accepted only when its stored checksum verifies, and the manifest maps the
//! checksum to the blob's role.

use super::Error;

/// The four bytes every container starts with.
pub const MAGIC: [u8; 4] = *b"DXBC";

/// Magic, checksum, version, total size and chunk count.
pub const HEADER_LEN: usize = 32;

/// A container checksum, as stored at bytes 4..20.
pub type Checksum = [u8; 16];

/// The checksum as 32 lower-case hex digits.
pub fn checksum_hex(checksum: &Checksum) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(32);
    for byte in checksum {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// `bytes` as a 4-byte little-endian word at `offset`, if it is all there.
pub(super) fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    let word = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}

/// The checksum the container stores (bytes 4..20).
pub fn stored_checksum(blob: &[u8]) -> Option<Checksum> {
    blob.get(4..20)?.try_into().ok()
}

/// The size a container at the start of `bytes` claims (bytes 24..28).
pub fn claimed_len(bytes: &[u8]) -> Option<usize> {
    if bytes.get(..4)? != MAGIC {
        return None;
    }
    usize::try_from(u32_at(bytes, 24)?).ok()
}

/// Whether `blob` is exactly one container whose stored checksum verifies.
pub fn verifies(blob: &[u8]) -> bool {
    claimed_len(blob) == Some(blob.len())
        && blob.len() >= HEADER_LEN
        && compute_checksum(blob).is_some_and(|sum| Some(sum) == stored_checksum(blob))
}

/// The checksum of `blob` as the D3D compiler computes it, or `None` when it
/// is shorter than the 20 bytes the checksum skips.
pub fn compute_checksum(blob: &[u8]) -> Option<Checksum> {
    let data = blob.get(20..)?;
    // The bit count is a 32-bit field; containers are far below 512 MiB.
    let bits = u32::try_from(data.len()).ok()?.wrapping_mul(8);
    let bits2 = (bits >> 2) | 1;
    let mut state = [0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let full = data.len() - data.len() % 64;
    for block in data[..full].as_chunks::<64>().0 {
        md5_block(&mut state, block);
    }
    let left = &data[full..];
    let mut block = [0u8; 64];
    if left.len() >= 56 {
        // The tail, 0x80 and zeros fill this block; the counts get their own.
        block[..left.len()].copy_from_slice(left);
        block[left.len()] = 0x80;
        md5_block(&mut state, &block);
        let mut last = [0u8; 64];
        last[..4].copy_from_slice(&bits.to_le_bytes());
        last[60..].copy_from_slice(&bits2.to_le_bytes());
        md5_block(&mut state, &last);
    } else {
        // Unlike MD5, the bit count leads the last block.
        block[..4].copy_from_slice(&bits.to_le_bytes());
        block[4..4 + left.len()].copy_from_slice(left);
        block[4 + left.len()] = 0x80;
        block[60..].copy_from_slice(&bits2.to_le_bytes());
        md5_block(&mut state, &block);
    }
    let mut out = [0u8; 16];
    for (lane, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *lane = word.to_le_bytes();
    }
    Some(out)
}

const SHIFTS: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, //
    5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, //
    4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, //
    6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

/// `floor(|sin(i + 1)| * 2^32)`.
const SINES: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

/// MD5's compression function on one 64-byte block.
fn md5_block(state: &mut [u32; 4], block: &[u8; 64]) {
    let mut x = [0u32; 16];
    for (word, bytes) in x.iter_mut().zip(block.as_chunks::<4>().0) {
        *word = u32::from_le_bytes(*bytes);
    }
    let [mut a, mut b, mut c, mut d] = *state;
    for (i, (&sine, &shift)) in SINES.iter().zip(&SHIFTS).enumerate() {
        let (f, g) = match i / 16 {
            0 => ((b & c) | (!b & d), i),
            1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
            2 => (b ^ c ^ d, (3 * i + 5) % 16),
            _ => (c ^ (b | !d), (7 * i) % 16),
        };
        let f = f.wrapping_add(a).wrapping_add(sine).wrapping_add(x[g]);
        a = d;
        d = c;
        c = b;
        b = b.wrapping_add(f.rotate_left(shift));
    }
    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
}

/// One chunk: its four-character tag and its body.
#[derive(Debug, Clone, Copy)]
pub struct Chunk<'a> {
    pub tag: [u8; 4],
    pub data: &'a [u8],
}

/// A verified container and its chunks, borrowing the blob.
#[derive(Debug, Clone)]
pub struct Container<'a> {
    pub checksum: Checksum,
    pub chunks: Vec<Chunk<'a>>,
}

impl<'a> Container<'a> {
    /// Parse `blob`, which must be exactly one container whose checksum
    /// verifies and whose chunks all lie inside it.
    pub fn parse(blob: &'a [u8]) -> Result<Self, Error> {
        if blob.get(..4) != Some(&MAGIC[..]) {
            return Err(Error::new("not a DXBC container (no magic)"));
        }
        if blob.len() < HEADER_LEN {
            return Err(Error::new(format!("container of {} bytes is shorter than its header", blob.len())));
        }
        let claimed = claimed_len(blob).unwrap_or(0);
        if claimed != blob.len() {
            return Err(Error::new(format!("container size field {claimed} is not the blob's {} bytes", blob.len())));
        }
        let checksum = stored_checksum(blob).ok_or_else(|| Error::new("container checksum missing"))?;
        if compute_checksum(blob) != Some(checksum) {
            return Err(Error::new("container checksum does not verify"));
        }
        let count = u32_at(blob, 28).unwrap_or(0) as usize;
        if count > (blob.len() - HEADER_LEN) / 4 {
            return Err(Error::new(format!("chunk count {count} does not fit the container")));
        }
        let mut chunks = Vec::with_capacity(count);
        for index in 0..count {
            let offset = u32_at(blob, HEADER_LEN + 4 * index).unwrap_or(u32::MAX) as usize;
            let header = blob
                .get(offset..offset.saturating_add(8))
                .ok_or_else(|| Error::new(format!("chunk {index} header past the end")))?;
            let tag = [header[0], header[1], header[2], header[3]];
            let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
            let data = blob
                .get(offset + 8..(offset + 8).saturating_add(size))
                .ok_or_else(|| Error::new(format!("chunk {index} body past the end")))?;
            chunks.push(Chunk { tag, data });
        }
        Ok(Self { checksum, chunks })
    }

    /// The first chunk tagged `tag`.
    pub fn chunk(&self, tag: [u8; 4]) -> Option<&'a [u8]> {
        self.chunks.iter().find(|chunk| chunk.tag == tag).map(|chunk| chunk.data)
    }
}

/// A well-formed container around `chunks`, its checksum written, for
/// tests that need a container the D3D compiler did not make.
#[cfg(test)]
pub(super) fn build(chunks: &[([u8; 4], &[u8])]) -> Vec<u8> {
    let table = HEADER_LEN + 4 * chunks.len();
    let mut blob = vec![0u8; table];
    blob[..4].copy_from_slice(&MAGIC);
    blob[20..24].copy_from_slice(&1u32.to_le_bytes());
    blob[28..32].copy_from_slice(&(chunks.len() as u32).to_le_bytes());
    for (index, (tag, data)) in chunks.iter().enumerate() {
        let offset = blob.len() as u32;
        blob[HEADER_LEN + 4 * index..HEADER_LEN + 4 * index + 4].copy_from_slice(&offset.to_le_bytes());
        blob.extend_from_slice(tag);
        blob.extend_from_slice(&(data.len() as u32).to_le_bytes());
        blob.extend_from_slice(data);
    }
    let total = blob.len() as u32;
    blob[24..28].copy_from_slice(&total.to_le_bytes());
    reseal(&mut blob);
    blob
}

/// Rewrite a container's stored checksum after its bytes changed.
#[cfg(test)]
pub(super) fn reseal(blob: &mut [u8]) {
    let sum = compute_checksum(blob).expect("container longer than 20 bytes");
    blob[4..20].copy_from_slice(&sum);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 20 header bytes (skipped) then `n` bytes of a fixed pattern.
    fn patterned(n: usize) -> Vec<u8> {
        let mut blob = vec![0u8; 20];
        blob.extend((0..n).map(|i| (i * 7 + 3) as u8));
        blob
    }

    /// Answers from the study's independent Python implementation
    /// (h2-dxbc/proof/py/dxbcscan.py), at every padding case: an empty tail,
    /// a short one, 55/56 (the two-block boundary), 63, whole blocks, and more.
    #[test]
    fn the_checksum_matches_the_study_s_python_at_every_padding_case() {
        let expected = [
            (0, "140d60f6b775e2ba4e4abed401b2e9a1"),
            (1, "06f94cb281d1981af4f9a91b370ae308"),
            (55, "9ab63592763f16cbf9faadc10871b3dc"),
            (56, "9631e575809c7fec27e1a79c6dbf0704"),
            (63, "69c87038086b06ae036a445580d52800"),
            (64, "702b2563302d9691eda44cda5fef4b68"),
            (119, "953cfe1c495908c5129cd5a6ae089ecd"),
            (120, "71f04dacbba086d5aef734027044308c"),
            (200, "5b549f280f46bcd28c57cf76172e3ba5"),
        ];
        for (n, hex) in expected {
            let sum = compute_checksum(&patterned(n)).unwrap();
            assert_eq!(checksum_hex(&sum), hex, "{n} bytes after the header");
        }
        // Must disagree: one byte changed changes it.
        let mut changed = patterned(64);
        changed[40] ^= 1;
        assert_ne!(checksum_hex(&compute_checksum(&changed).unwrap()), "702b2563302d9691eda44cda5fef4b68");
        assert_eq!(compute_checksum(&[0u8; 19]), None);
    }

    #[test]
    fn a_container_parses_its_chunks_and_refuses_damage() {
        let blob = build(&[(*b"RDEF", &[1, 2, 3, 4]), (*b"SHEX", &[5, 6, 7, 8, 9, 10, 11, 12])]);
        assert!(verifies(&blob));
        let container = Container::parse(&blob).unwrap();
        assert_eq!(container.chunks.len(), 2);
        assert_eq!(container.chunk(*b"SHEX"), Some(&[5u8, 6, 7, 8, 9, 10, 11, 12][..]));
        assert_eq!(container.chunk(*b"ISGN"), None);

        // A changed body byte fails the checksum.
        let mut damaged = blob.clone();
        *damaged.last_mut().unwrap() ^= 0x40;
        assert!(!verifies(&damaged));
        assert!(Container::parse(&damaged).unwrap_err().to_string().contains("checksum"));

        // A size field that is not the blob's length.
        let mut longer = blob.clone();
        longer.push(0);
        assert!(!verifies(&longer));
        assert!(Container::parse(&longer).is_err());

        // A chunk that runs past the end, resealed so only the bounds fail.
        let mut past = blob.clone();
        let first = u32_at(&past, HEADER_LEN).unwrap() as usize;
        past[first + 4..first + 8].copy_from_slice(&1000u32.to_le_bytes());
        reseal(&mut past);
        assert!(verifies(&past));
        assert!(Container::parse(&past).unwrap_err().to_string().contains("past the end"));

        // No magic.
        let mut no_magic = blob;
        no_magic[0] = b'X';
        assert!(Container::parse(&no_magic).is_err());
        assert!(Container::parse(b"DXBC").is_err());
    }
}
