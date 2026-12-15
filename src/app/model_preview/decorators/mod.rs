//! Decorator sets: the grass, flowers and rocks a level scatters by the
//! thousand, previewed on a patch of ground of their own.
//!
//! Halo 3, ODST, Reach and Halo 4 share one design. A set names a render
//! model whose one mesh holds a subpart per decorator type, a texture that is
//! its only material, and the explicit shader its `render shader` chooses.
//! The game draws each type as one strip, instanced per placement.
//!
//! A level bakes where its decorators stand and how they are lit, so a set on
//! its own has neither. The preview lays them out the way the game's brush
//! does ([`layout`]), from the ranges each type gives. See
//! `docs/decorator-preview-plan.md`.
//!
//! Every flag and enum is read by its option name from the tag's own layout.
//! Layouts add and drop options: the newer Halo 3 maps' sets have a third
//! render flag, and Reach renamed every `render shader` option.

mod bake;
mod halo2;
mod halo_ce;
mod instances;
mod lighting;
mod material;
mod stream;

pub(in crate::app::model_preview) use bake::{PERMUTATION, bake_placements, relayout, type_name};
pub(in crate::app::model_preview) use lighting::{baked_light, placement_light};
// The wgpu object view packs a set's placements as the GL preview does
// (`next::games::halo3::object_decorators`).
pub(in crate::app::model_preview) use instances::{INSTANCE_BYTES, InstanceLayout, pack};
pub(in crate::app::model_preview) use halo_ce::{DetailFacing, bake_halo_ce, detail_object_pass};
pub(in crate::app::model_preview) use halo2::{bake_halo_2, halo_2_type_name};
pub(in crate::app::model_preview) use halo2::{PREVIEW_MODEL_LIGHT, placement_color};
pub(in crate::app::model_preview) use material::{
    resolve_decorator_material, resolve_detail_object_material,
};
pub(in crate::app::model_preview) use stream::DecoratorStream;

// The set, its reading and its layout are the engine's.
pub(in crate::app::model_preview) use blam_sim::decorators::decorator_lod_reach::{DetailLevels, blocks};
pub(in crate::app::model_preview) use blam_sim::decorators::decorator_placement::Placement;
pub(in crate::app::model_preview) use blam_sim::decorators::decorator_placement_reach::{Layout, scatter};
pub(in crate::app::model_preview) use blam_sim::decorators::decorator_tag_definitions::{
    DecoratorSet, DecoratorShader, DecoratorType, read_decorator_set,
};
#[cfg(test)]
pub(in crate::app::model_preview) use blam_sim::decorators::decorator_tag_definitions::DecoratorMesh;
pub(in crate::app::model_preview) use blam_sim::decorators::decorator_tag_definitions_halo2::{
    ClassKind, Halo2Set, read_halo_2_set,
};
#[cfg(test)]
pub(in crate::app::model_preview) use blam_sim::decorators::decorator_tag_definitions_halo2::{
    Class as Halo2Class, Permutation as Halo2Permutation,
};
pub(in crate::app::model_preview) use blam_sim::decorators::decorators_halo2::placement::{Record, scatter_halo_2};
pub(in crate::app::model_preview) use blam_sim::scenario::wind_definitions::WindDefinition;
pub(in crate::app::model_preview) use blam_sim::structures::detail_object_definitions_halo1::{
    DetailType as HaloCeDetailType, HaloCeCollection, read_halo_ce_collection,
};
#[cfg(test)]
pub(in crate::app::model_preview) use blam_sim::structures::detail_object_tool_handler_halo1::Instance as HaloCeInstance;
pub(in crate::app::model_preview) use blam_sim::structures::detail_object_tool_handler_halo1::scatter_halo_ce;

#[cfg(test)]
mod tests;
