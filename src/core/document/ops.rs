//! The edits the UI collects while it draws and applies afterwards, once
//! nothing borrows the tag: field values, function bytes, block structure,
//! shader parameters and model variants.

// The edits themselves are the engine's: these names are where the panes
// find them.
pub(crate) use blam_tags::models::model_variants::{ModelVariantOp, ModelVariantRegionChoice};
pub(crate) use blam_tags::render_method::editing::{
    FunctionOutput, ShaderOp, ShaderParamInitialAnimated, ShaderParamInitialField, ShaderParamOp, ShaderParameterKind,
};
pub(crate) use blam_tags::render_method::editing_halo2::H2ShaderParamOp;
pub(crate) use blam_tags::tag_files::tag_group_editing::block_edits::{BlockEdit, block_capacity, block_count_fits};

#[derive(Clone)]
pub(crate) struct PendingFieldEdit {
    pub(crate) path: String,
    pub(crate) input: String,
}

#[derive(Clone)]
/// Replacement bytes for one function's backing storage.
/// The whole blob is retained so edits can preserve unrecognized layout bytes.
pub(crate) struct FunctionDataOp {
    pub(crate) block_path: String,
    pub(crate) data: Vec<u8>,
}

/// A deferred structural edit to the block at `path`, applied to the tag
/// after the immutable render borrow ends.
#[derive(Clone)]
pub(crate) struct BlockOp {
    pub(crate) path: String,
    pub(crate) kind: BlockEdit,
}

/// One edit to a string list tag's strings, with the game the edit was made
/// for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StringListOp {
    pub(crate) game: Option<blam_tags::game::GameId>,
    pub(crate) edit: blam_tags::string_list::StringListEdit,
}
