//! A Halo 2 decorator's or Halo CE detail object's placement, as one vertex
//! of the stream beside the model's vertices.

/// One vertex of the stream.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct DecoratorStreamVertex {
    /// `POSITION0`: a quad's or detail object's placement, else the vertex
    /// where it lies.
    pub origin: [f32; 3],
    /// `COLOR0`: a sprite's, decal's or detail object's colour, as the game
    /// bakes it.
    pub color: [f32; 4],
    /// Halo 2's `TEXCOORD4`, a quad's corner's offset from its placement; Halo
    /// CE's `COLOR1`, a detail object's frame, type and corner over 255.
    pub offset: [f32; 3],
    /// Halo 2's `TEXCOORD5`: an axis-rotating quad's axis.
    pub axis: [f32; 3],
}

// Its layout: `repr(C)`, thirteen `f32`s at their natural alignment, nothing
// between or after them (the size is checked below).
const _: () = assert!(std::mem::size_of::<DecoratorStreamVertex>() == 13 * 4);
