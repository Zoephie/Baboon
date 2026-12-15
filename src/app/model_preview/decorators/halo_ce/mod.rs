//! Halo CE's detail objects drawn with Game Shaders ([`shading`]). The
//! collection, its reading, the brush, the colour Sapien bakes and the quads
//! are the engine's
//! (`blam_sim::structures::{detail_object_definitions_halo1,
//! detail_object_tool_handler_halo1, structure_detail_objects_halo1}`).

mod shading;

pub(in crate::app::model_preview) use shading::{DetailFacing, detail_object_pass};

#[cfg(test)]
mod tests;
