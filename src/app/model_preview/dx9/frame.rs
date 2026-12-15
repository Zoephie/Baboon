//! What the dx9 passes read off a frame: which layers draw, which lightmap
//! layer lights them, and which way the object's light comes from.

use crate::app::model_preview::common::camera::camera_light;
use crate::app::model_preview::frame::ModelGpuFrame;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use blam_sim::render::render_lights_dx9::object_light_direction;

impl ModelGpuFrame {
    /// The passes are the game's shaders, so they draw with Game Shaders on
    /// alone, the transparent ones too; the camo layer only with camo on.
    pub(in crate::app::model_preview) fn dx9_draws(&self, layer: Dx9Layer) -> bool {
        self.game_shaders && (layer != Dx9Layer::ActiveCamo || self.active_camo)
    }

    pub(in crate::app::model_preview) fn dx9_lightmap_layer(&self) -> Dx9Layer {
        if self.default_lights {
            Dx9Layer::Lightmap
        } else {
            Dx9Layer::ObjectLightmap
        }
    }

    /// Which way the object path's direct light lies from a surface.
    pub(in crate::app::model_preview) fn dx9_object_light(&self) -> [f32; 3] {
        if self.light_follows_camera {
            camera_light(self.camera.yaw, self.camera.pitch)
        } else {
            object_light_direction()
        }
    }
}
