//! The edits the UI collects while it draws and applies afterwards, once
//! nothing borrows the tag: field values, function bytes, block structure,
//! shader parameters and model variants.

/// A missing or zero schema limit means the block has no count limit.
pub(crate) fn block_capacity(max_count: Option<u32>) -> Option<usize> {
    max_count.filter(|&limit| limit != 0).map(|limit| limit as usize)
}

/// Existing oversized tags can still be repaired or replaced in place.
pub(crate) fn block_count_fits(max_count: Option<u32>, current: usize, next: usize) -> bool {
    next <= current || block_capacity(max_count).is_none_or(|limit| next <= limit)
}

/// A shader parameter's `parameter type`, in the enum of the block it is
/// written into: a render method's `parameters[]` or a material's
/// `material parameters[]`. The two enums order their options differently
/// (a material's `real` is 1, a render method's 2), so an edit carries the
/// option and is written by its name, never by an index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShaderParameterKind {
    RenderMethod(blam_tags::render_method::RenderMethodParameterType),
    Material(blam_tags::material::MaterialParameterType),
}

/// What a function drives, named by the enum of the block it came from: a
/// render method's animated parameter, a material's function parameter, or
/// a Halo 2 shader's animation property. Their indices mean different
/// things, so they are never compared across sources, and a function's
/// `type` is written by the option's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FunctionOutput {
    RenderMethod(blam_tags::render_method::RenderMethodAnimatedParameterType),
    Material(blam_tags::material::MaterialFunctionType),
    Halo2(blam_tags::render_method::Halo2ShaderAnimationType),
}

impl FunctionOutput {
    /// The option's schema name.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::RenderMethod(kind) => kind.into(),
            Self::Material(kind) => kind.into(),
            Self::Halo2(kind) => kind.into(),
        }
    }
}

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

#[derive(Clone)]
/// Atomic structural mutations needed by classic Halo 2 shader parameters.
/// These operations defer block creation and byte writes until immutable render
/// borrows have ended; unknown bytes in existing function blobs must survive.
pub(crate) enum H2ShaderParamOp {
    EnsureAnimationProperty {
        parameters_block_path: String,
        parameter_name: String,
        /// The `type` a parameter this creates gets.
        parameter_type: blam_tags::render_method::Halo2ShaderParameterType,
        /// The animation property's `type`, found or created by it.
        animation_type: blam_tags::render_method::Halo2ShaderAnimationType,
        initial_function_data: Vec<u8>,
        /// The function's own fields beside its data: [`ShaderOp::wrapper_fields`].
        wrapper_fields: Vec<ShaderParamInitialField>,
    },
    EditFunctionData {
        block_path: String,
        data: Vec<u8>,
    },
    EditTemplateBackedValue {
        parameters_block_path: String,
        parameter_name: String,
        parameter_type: blam_tags::render_method::Halo2ShaderParameterType,
        field: String,
        input: String,
    },
}

/// A deferred structural edit to a block (add/insert/duplicate/delete),
/// applied to the tag after the immutable render borrow ends.
/// The copied elements a paste, duplicate or replace carries are shared
/// (`Arc<[_]>`), as the clipboard holds them: staging an op, and the editor's
/// candidate it applies to first, take no copy of them.
#[derive(Clone)]
pub(crate) enum BlockOpKind {
    Add,
    Insert(usize),
    Duplicate(usize),
    Delete(usize),
    DeleteAll,
    /// Final ordering: each new position identifies its original element.
    Reorder { order: Vec<usize> },
    /// Insert copied element(s) at the given index.
    Paste {
        at: usize,
        elements: std::sync::Arc<[blam_tags::TagBlockElement]>,
    },
    /// Insert copies of elements of this same block, taken in its current
    /// order, at the given index. The insert is `Paste`'s; the difference is
    /// what the copies' index fields mean. A pasted element came from another
    /// tag or another time, so its indices are left as authored. A duplicate's
    /// mean exactly what the original's do, so they are remapped with every
    /// other reference -- as a single `Duplicate` does -- and a copy that named
    /// the entry after it still names that entry once the copies push it along.
    Duplicates {
        at: usize,
        elements: std::sync::Arc<[blam_tags::TagBlockElement]>,
    },
    /// Replace the element at `at` with the copied element(s).
    ReplaceElement {
        at: usize,
        elements: std::sync::Arc<[blam_tags::TagBlockElement]>,
    },
    /// Clear the block and fill it with the copied element(s).
    ReplaceBlock {
        elements: std::sync::Arc<[blam_tags::TagBlockElement]>,
    },
    /// Append zero-filled elements until the block holds at least `len`,
    /// set `field` of every other appended element to `fill` when there is
    /// one, then set `field` of element `index` to `input`. One op, so the
    /// new slots and the value apply (and undo) together; field edits
    /// otherwise apply before block ops and could not reach a slot added in
    /// the same batch. Appending moves no index, so nothing is remapped.
    GrowAndSet {
        len: usize,
        index: usize,
        field: String,
        input: String,
        fill: Option<String>,
    },
}

#[derive(Clone)]
pub(crate) struct BlockOp {
    pub(crate) path: String,
    pub(crate) kind: BlockOpKind,
}

/// A deferred shader mutation: append one `animated parameters[]` element to
/// the given block path, then initialise its `type` and `function/data`
/// fields. Applied after the frame's draw pass, like `BlockOp`, but in its
/// own pass so the add + field init can be done atomically.
#[derive(Clone)]
pub(crate) struct ShaderOp {
    /// Absolute path to the `animated parameters` block, e.g.
    /// `render_method/parameters[2]/animated parameters`.
    pub(crate) animated_block_path: String,
    /// What the function drives: its `type`, written by name.
    pub(crate) output: FunctionOutput,
    /// The initial `mapping_function` blob, written into `function/data` as
    /// it is.
    pub(crate) initial_function: Vec<u8>,
    /// The function's own fields beside its data (`input name`, `range
    /// name`, `time period`), set on the new element: a pasted function
    /// brings them along. A field this tag's layout lacks is skipped.
    pub(crate) wrapper_fields: Vec<ShaderParamInitialField>,
}

/// A deferred shader mutation: create a new `parameters[]` element, set its
/// `parameter name`, then initialise one or more leaf fields. Used when the
/// user edits a shader parameter that has no existing instance in the tag.
#[derive(Clone)]
pub(crate) struct ShaderParamOp {
    /// Absolute path to the `parameters` block, e.g. `render_method/parameters`.
    pub(crate) parameters_block_path: String,
    /// The parameter name to write into the new element's `parameter name`.
    pub(crate) parameter_name: String,
    /// The new element's `parameter type`, written by name before
    /// `initial_fields`; `None` leaves the block's default.
    pub(crate) parameter_type: Option<ShaderParameterKind>,
    /// Leaf field edits relative to the newly-created parameter element.
    pub(crate) initial_fields: Vec<ShaderParamInitialField>,
    /// Animated parameter children to append below the newly-created element.
    pub(crate) animated_parameters: Vec<ShaderParamInitialAnimated>,
}

#[derive(Clone)]
pub(crate) struct ShaderParamInitialField {
    pub(crate) field: String,
    pub(crate) input: String,
}

#[derive(Clone)]
pub(crate) struct ShaderParamInitialAnimated {
    /// [`ShaderOp::output`].
    pub(crate) output: FunctionOutput,
    /// [`ShaderOp::initial_function`].
    pub(crate) initial_function: Vec<u8>,
    /// [`ShaderOp::wrapper_fields`].
    pub(crate) wrapper_fields: Vec<ShaderParamInitialField>,
}

#[derive(Clone)]
pub(crate) enum ModelVariantOp {
    Create {
        name: String,
        regions: Vec<ModelVariantRegionChoice>,
    },
    Update {
        variant_index: usize,
        regions: Vec<ModelVariantRegionChoice>,
    },
}

#[derive(Clone)]
pub(crate) struct ModelVariantRegionChoice {
    pub(crate) region_name: String,
    pub(crate) permutation_name: String,
}

/// One edit to a string list tag's strings, with the game the edit was made
/// for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StringListOp {
    pub(crate) game: Option<blam_tags::game::GameId>,
    pub(crate) edit: blam_tags::string_list::StringListEdit,
}
