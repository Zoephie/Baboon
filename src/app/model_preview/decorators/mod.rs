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
mod gpu;
mod halo2;
mod halo_ce;
mod instances;
mod layout;
mod lod;
mod material;
mod read;
mod shader;
mod stipple;
mod stream;
mod wind;

pub(in crate::app::model_preview) use bake::{PERMUTATION, bake_placements, relayout, type_name};
pub(in crate::app::model_preview) use gpu::{
    DecoratorBuffers, INSTANCE_ATTRIBUTES, baked_light, decorator_value, placement_light,
};
// The wgpu object view packs a set's placements as the GL preview does
// (`next::games::halo3::object_decorators`).
#[cfg_attr(not(feature = "wgpu-preview"), allow(unused_imports))]
pub(in crate::app::model_preview) use instances::{INSTANCE_BYTES, InstanceLayout, pack};
pub(in crate::app::model_preview) use halo_ce::{
    DetailFacing, bake_halo_ce, detail_object_pass, halo_ce_vertex_constants,
    read_halo_ce_collection, scatter_halo_ce,
};
#[cfg_attr(not(feature = "wgpu-preview"), allow(unused_imports))]
pub(in crate::app::model_preview) use halo_ce::{DetailType as HaloCeDetailType, HaloCeCollection};
#[cfg(test)]
pub(in crate::app::model_preview) use halo_ce::Instance as HaloCeInstance;
pub(in crate::app::model_preview) use halo2::{
    HALO_2_RIGID_CONSTANTS, bake_halo_2, halo_2_type_name, halo_2_vertex_constants,
    read_halo_2_set, scatter_halo_2,
};
#[cfg_attr(not(feature = "wgpu-preview"), allow(unused_imports))]
pub(in crate::app::model_preview) use halo2::{PREVIEW_MODEL_LIGHT, placement_color};
#[cfg_attr(not(feature = "wgpu-preview"), allow(unused_imports))]
pub(in crate::app::model_preview) use halo2::{ClassKind, Halo2Set, Record};
#[cfg(test)]
pub(in crate::app::model_preview) use halo2::{Class as Halo2Class, Permutation as Halo2Permutation};
pub(in crate::app::model_preview) use layout::{Layout, scatter};
pub(in crate::app::model_preview) use lod::DetailLevels;
#[cfg_attr(not(feature = "wgpu-preview"), allow(unused_imports))]
pub(in crate::app::model_preview) use lod::blocks;
pub(in crate::app::model_preview) use material::{
    resolve_decorator_material, resolve_detail_object_material,
};
pub(in crate::app::model_preview) use read::read_decorator_set;
pub(in crate::app::model_preview) use shader::DecoratorShader;
pub(in crate::app::model_preview) use stream::{
    DECORATOR_STREAM_ATTRIBUTES, DecoratorStream, DecoratorStreamVertex,
};
pub(in crate::app::model_preview) use wind::WindDefinition;

#[cfg(test)]
mod tests;

/// A decorator set, as the preview draws it.
#[derive(Debug, Clone, Default)]
pub(crate) struct DecoratorSet {
    /// The shader `render shader` names; `None` for an option this build
    /// does not know.
    pub shader: Option<DecoratorShader>,
    /// `render two sided`: drawn with no culling.
    pub two_sided: bool,
    /// `translucency A`, `B`, `C` and `translucency`, as the tag has them:
    /// the shader's `translucency`, which its dynamic lights and sun read.
    pub translucency: [f32; 4],
    /// `wavelength X`, `wavelength Y`, `wave speed` and `wave frequency`: the
    /// wavy shader's `wave_flow`, as the tag has them.
    pub wave: [f32; 4],
    /// `shaded dark` and `shaded bright`: the shaded shader's `contrast`.
    pub shaded: [f32; 2],
    /// Halo 3's and ODST's `start fade` and `end fade`.
    pub fade_range: Option<[f32; 2]>,
    /// The wind it sways in: the globals' default.
    pub wind: Option<std::sync::Arc<WindDefinition>>,
    pub types: Vec<DecoratorType>,
    /// Each type's mesh, by type: the nearest level's. Shared, so a change
    /// of layout copies the placements and not the geometry.
    pub meshes: std::sync::Arc<[DecoratorMesh]>,
    /// Reach's and Halo 4's further levels' meshes, by type, in the order
    /// their slots name them: model `n` is `levels[n − 1]`.
    pub levels: std::sync::Arc<[Vec<DecoratorMesh>]>,
    /// Reach's and Halo 4's levels and how the game picks between them.
    pub detail: Option<lod::DetailLevels>,
    /// The pattern the game stipples its levels' cross-fade through.
    pub stipple: Option<std::sync::Arc<Stipple>>,
    /// The patch [`Self::placements`] fill.
    pub layout: Layout,
    /// A Halo 2 set's own: its classes, models and placements. Its types
    /// are its permutations, which [`Self::types`] names alone.
    pub halo2: Option<std::sync::Arc<halo2::Halo2Set>>,
    /// A Halo CE detail object collection's own: its sprite plate and
    /// instances. Its types are its own, which [`Self::types`] names.
    pub halo_ce: Option<std::sync::Arc<halo_ce::HaloCeCollection>>,
    /// Where the preview stands each decorator.
    pub placements: Vec<Placement>,
}

/// One `decorator types` element: which mesh it draws, and the ranges the
/// brush picks each placement's look from.
#[derive(Debug, Clone, Default)]
pub(crate) struct DecoratorType {
    /// The render model instance placement its `mesh` names.
    pub mesh_name: String,
    pub random_rotation: bool,
    /// Reach's and Halo 4's `align random` without `align to normal`, which
    /// the game takes first: its up turned to a random direction.
    pub align_random: bool,
    pub scale: [f32; 2],
    /// In degrees.
    pub tilt: [f32; 2],
    pub wind: [f32; 2],
    /// `color 0`, `color 1` and `color 2`, which a placement mixes.
    pub colors: [[f32; 3]; 3],
    pub ground_tint: [f32; 2],
    pub hover: [f32; 2],
    pub minimum_distance: f32,
    /// Reach's and Halo 4's `placement weight`; Halo 3's types have none, and
    /// are picked evenly.
    pub placement_weight: Option<f32>,
}

/// One type's mesh: its subpart of the render model's decorator mesh, as the
/// strip the game draws and as a triangle list.
#[derive(Debug, Clone, Default)]
pub(crate) struct DecoratorMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub texcoords: Vec<[f32; 2]>,
    /// The strip, `u32::MAX` where it restarts.
    pub strip: Vec<u32>,
    pub indices: Vec<u32>,
}

/// The stipple pattern: a value a pixel, tiled over the screen.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Stipple {
    pub size: [usize; 2],
    pub values: Vec<u8>,
}

/// One decorator stood on the ground, as the game's placement keeps it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placement {
    pub type_index: usize,
    pub position: [f32; 3],
    /// A unit quaternion, `[x, y, z, w]`.
    pub rotation: [f32; 4],
    pub scale: f32,
    /// How far the wind moves it, from the type's wind range.
    pub motion: f32,
    /// The type's three colours mixed at random.
    pub tint: [f32; 3],
    /// How far its colour leans toward the ground's.
    pub ground_tint: f32,
}

impl DecoratorSet {
    /// Model `model`'s meshes, by type: 0 the nearest.
    pub(crate) fn level_meshes(&self, model: usize) -> Option<&[DecoratorMesh]> {
        match model {
            0 => Some(&self.meshes),
            _ => self.levels.get(model - 1).map(Vec::as_slice),
        }
    }

    /// How many levels it has: 1 where the game has no others.
    pub(crate) fn level_count(&self) -> usize {
        1 + self.levels.len()
    }

    /// The level the layout draws whole: the Distance card's, within the
    /// levels it has.
    pub(crate) fn shown_level(&self) -> usize {
        self.layout.level.min(self.level_count() - 1)
    }

    /// Whether its shader moves it on the clock: the wind's, or the waves'.
    pub(crate) fn moves(&self) -> bool {
        self.layout.sway && self.shader.is_some_and(DecoratorShader::moves)
    }

    /// How many of type `index` the patch stands.
    #[cfg(test)]
    pub(crate) fn placed(&self, index: usize) -> usize {
        if let Some(set) = &self.halo2 {
            return set
                .records
                .iter()
                .filter(|record| set.type_index(record.class, record.permutation) == index)
                .count();
        }
        if let Some(collection) = &self.halo_ce {
            return collection
                .instances
                .iter()
                .filter(|instance| instance.type_index == index)
                .count();
        }
        self.placements
            .iter()
            .filter(|placement| placement.type_index == index)
            .count()
    }

    /// [`Self::placed`] for every type, in one pass over the placements: a
    /// card listing the types would otherwise walk them once per type.
    pub(crate) fn placed_counts(&self) -> Vec<usize> {
        let mut counts = vec![0usize; self.types.len()];
        let types: Vec<usize> = if let Some(set) = &self.halo2 {
            // Each class's first type, as `type_index` sums them.
            let mut first = Vec::with_capacity(set.classes.len());
            let mut sum = 0;
            for class in &set.classes {
                first.push(sum);
                sum += class.permutations.len();
            }
            set.records
                .iter()
                .filter_map(|record| Some(first.get(record.class)? + record.permutation))
                .collect()
        } else if let Some(collection) = &self.halo_ce {
            collection.instances.iter().map(|instance| instance.type_index).collect()
        } else {
            self.placements.iter().map(|placement| placement.type_index).collect()
        };
        for index in types {
            if let Some(count) = counts.get_mut(index) {
                *count += 1;
            }
        }
        counts
    }

    /// How many the patch stands in all, from whichever game's placements
    /// it keeps: Halo 2's records, Halo CE's instances or the later games'.
    pub(crate) fn placed_total(&self) -> usize {
        if let Some(set) = &self.halo2 {
            return set.records.len();
        }
        if let Some(collection) = &self.halo_ce {
            return collection.instances.len();
        }
        self.placements.len()
    }

    /// Whether type `index` has anything to draw.
    pub(crate) fn draws_type(&self, index: usize) -> bool {
        if let Some(set) = &self.halo2 {
            return set.draws(index);
        }
        if let Some(collection) = &self.halo_ce {
            return collection.draws(index);
        }
        self.meshes
            .get(index)
            .is_some_and(|mesh| !mesh.indices.is_empty())
    }

    /// The type a batch's region names ([`bake::type_name`]).
    ///
    /// The name begins with the type's index, so that is read and checked
    /// against the type it names: it runs per batch every frame, and building
    /// each type's name to compare would allocate for every one.
    pub(crate) fn type_of_region(&self, region: &str) -> Option<usize> {
        let (number, mesh_name) = match region.split_once(": ") {
            Some((number, mesh_name)) => (number, mesh_name),
            None => (region, ""),
        };
        let index: usize = number.parse().ok()?;
        let named = self.types.get(index)?;
        (named.mesh_name == mesh_name).then_some(index)
    }
}
