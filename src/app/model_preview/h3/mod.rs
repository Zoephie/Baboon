//! Halo 3 and ODST: their objects' features (lights, leaves, VISR and the
//! motion suck) and their place in the gen3 pipeline (`render.rs`): the self
//! shadow, the object lights, the picture effects, and their bloom and
//! composite. Reach's flares read through `lights.rs` too. What Halo 3
//! shares with Reach and Halo 4 is in `gen3`.

pub(in crate::app::model_preview) mod attached;
pub(in crate::app::model_preview) mod bloom;
pub(in crate::app::model_preview) mod cloth;
pub(in crate::app::model_preview) mod composite;
mod features;
pub(crate) mod leaves;
mod light_pass;
pub(crate) mod lights;
pub(in crate::app::model_preview) mod object;
pub(in crate::app::model_preview) mod render;
pub(in crate::app::model_preview) mod rules;
pub(in crate::app::model_preview) mod shadow;
pub(in crate::app::model_preview) mod slot;
pub(crate) mod vision;
mod vision_pass;

/// What only a Halo 3 or ODST object brings to its preview: its lights,
/// shield override, leaves, VISR and motion blur.
#[derive(Debug, Clone, Default)]
pub(crate) struct H3Features {
    /// The model's own `shield impact parameter override`.
    pub shield: Option<std::sync::Arc<super::gen3::shaders::Gen3ShieldSettings>>,
    /// What each object in the preview (the opened one, 0, and those
    /// attached) gives its own shield impact.
    pub object_shields: Vec<super::gen3::shaders::Gen3ObjectShield>,
    pub lights: Vec<super::h3::lights::H3Light>,
    pub leaves: Vec<std::sync::Arc<super::h3::leaves::H3LeavesAt>>,
    /// ODST's VISR, for an object with an effect that turns it on.
    pub vision: Option<std::sync::Arc<super::h3::vision::H3Vision>>,
    /// ODST's motion blur, for an object with an effect that moves the view.
    pub motion_blur: Option<super::h3::vision::H3MotionBlur>,
    /// The main object's class in `hud_camera_view`'s table, kept for an
    /// attached object's screen effect that turns VISR on: its settings are
    /// read by the class of the object being looked through, not the
    /// attachment's.
    pub vision_class: Option<usize>,
    /// Each vertex's baked colour (`raw_vertex.vertex color`), parallel to
    /// the preview's vertices up to the last vertex of a mesh flagged `mesh
    /// has vertex color` (empty when none is; a vertex past the end is
    /// black).
    pub vertex_colors: Vec<[f32; 3]>,
    /// The batches (`RenderModelPreview::batches` indices) of meshes flagged
    /// `mesh has vertex color`: an object draws them with the
    /// `static_per_vertex_color` entry, reading [`Self::vertex_colors`]
    /// (Ares `render/render_mesh.cpp:536`).
    pub vertex_color_batches: Vec<usize>,
}
