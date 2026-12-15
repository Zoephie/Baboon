//! Halo 2 classic shader fixtures for tests of the document writers, shared
//! with the app's shader grid tests.

use crate::core::document::apply::{apply_field_edit, apply_one_block_op};
use crate::core::document::ops::{BlockOp, BlockOpKind};
use crate::core::test_kits::test_definition_path;
use blam_tags::{H2Function, TagFile};

/// An empty Halo 2 `shader` in its classic container.
pub(crate) fn h2_classic_shader_tag() -> TagFile {
    let mut tag = TagFile::new(test_definition_path("halo2_mcc/shader.json")).unwrap();
    let mut header = vec![0; 64];
    header[36..40].copy_from_slice(b"hsmr");
    header[56..58].copy_from_slice(&0u16.to_le_bytes());
    header[60..64].copy_from_slice(b"!MLB");
    tag.container = blam_tags::tag_files::single_tag_file::TagContainer::Classic {
        engine: blam_tags::tag_files::tag_files_dx9::ClassicEngine::Halo2V4,
        header,
    };
    tag
}

/// A Halo 2 shader with `index + 1` parameters and one animation property
/// on parameter `index`, and the path of that property's function bytes.
pub(crate) fn h2_shader_with_animation(index: usize) -> (TagFile, String) {
    let mut tag = h2_classic_shader_tag();
    for _ in 0..=index {
        add(&mut tag, "parameters");
    }
    add(&mut tag, &format!("parameters[{index}]/animation properties"));
    (tag, format!("parameters[{index}]/animation properties[0]/function/data"))
}

fn add(tag: &mut TagFile, path: &str) {
    apply_one_block_op(tag, &BlockOp { path: path.to_owned(), kind: BlockOpKind::Add }).unwrap();
}

/// Write `tag` atomically to a temporary file, which verifies it reads back.
pub(crate) fn assert_h2_write_atomic_verifies(tag: &TagFile, name: &str) {
    let path = crate::core::test_kits::unique_temp_path(name).with_extension("shader");
    let _ = std::fs::remove_file(&path);
    tag.write_atomic(&path)
        .unwrap_or_else(|error| panic!("write_atomic verification failed for {}: {error}", path.display()));
    let _ = std::fs::remove_file(&path);
}

/// Fill the byte block at `block_path` with `data`, which must be a Halo 2
/// function.
pub(crate) fn seed_halo2_function_byte_block(tag: &mut TagFile, block_path: &str, data: &[u8]) {
    H2Function::parse(data).expect("seed data is an H2 block");
    seed_halo2_raw_function_byte_block(tag, block_path, data);
}

/// Fill the byte block at `block_path` with `data` as it is.
pub(crate) fn seed_halo2_raw_function_byte_block(tag: &mut TagFile, block_path: &str, data: &[u8]) {
    apply_one_block_op(tag, &BlockOp { path: block_path.to_owned(), kind: BlockOpKind::DeleteAll }).unwrap();
    for (index, byte) in data.iter().copied().enumerate() {
        add(tag, block_path);
        apply_field_edit(tag, &format!("{block_path}[{index}]/Value"), &(byte as i8).to_string()).unwrap();
    }
}

/// The bytes of the byte block at `block_path`.
pub(crate) fn halo2_function_bytes(tag: &TagFile, block_path: &str) -> Option<Vec<u8>> {
    let block = tag.root().field_path(block_path)?.as_block()?;
    block.iter().map(|element| element.read_int_any("Value").map(|value| value as i8 as u8)).collect()
}
