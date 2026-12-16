//! What a Halo CE level draws for a material whose Game Shaders passes
//! could not be made (issue 18: a kit whose `shaders\fx` the level could
//! not find left every structure and object material without passes, and
//! the level drew nothing but its clear colour): the plain stage's fill,
//! the material's base map times its colour, shaded by the headlight, on
//! the game's own vertices. The load notes why each one is plain.

use std::sync::Arc;

use blam_sim::tag_files::tag_fields::elements;
use blam_sim::tag_files::tag_fields::ref_path;
use blam_sim::bitmaps::bitmap_images::Image;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::VertexLayoutId;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_plain::MATERIAL;
use blam_render::render::render_plain::PlainMaterial;

use super::materials::image_texture;

/// How the note of a material drawn plainly ends (`ce_compose::plain_warning`
/// counts them).
pub const DRAWN_PLAINLY: &str = "; drawn plainly";

/// Halo CE's shader groups a level draws, by name and tag.
pub const SHADER_GROUPS: [(&str, [u8; 4]); 9] = [
    ("shader_environment", *b"senv"),
    ("shader_model", *b"soso"),
    ("shader_transparent_generic", *b"sotr"),
    ("shader_transparent_chicago", *b"schi"),
    ("shader_transparent_chicago_extended", *b"scex"),
    ("shader_transparent_glass", *b"sgla"),
    ("shader_transparent_water", *b"swat"),
    ("shader_transparent_meter", *b"smet"),
    ("shader_transparent_plasma", *b"spla"),
];

/// The map a plain fallback of `shader` (of group `tag`) shows: its `base
/// map` (an environment, a model, water), `diffuse map` (glass), `map` (a
/// meter), or its first `maps` element's (generic, chicago).
pub(in crate::app::model_preview) fn fallback_map(reader: &TagReader, tag: [u8; 4], shader: &str) -> Option<String> {
    let (group, _) = SHADER_GROUPS.iter().find(|(_, group)| *group == tag)?;
    let tag = reader.load(shader, group, tag).ok()?;
    let root = tag.root();
    let named = ["base map", "diffuse map", "map"].into_iter().find_map(|name| ref_path(root, name).filter(|path| !path.is_empty()));
    named.or_else(|| elements(root, "maps").first().and_then(|map| map.read_tag_ref_path("map")).filter(|path| !path.is_empty()))
}

/// The colour a fallback without a base map is filled with: the plain
/// frame's untextured grey.
const UNTEXTURED: [f32; 4] = [0.75, 0.75, 0.75, 1.0];

/// A material drawn plainly in the game's frame: [`PlainMaterial`]'s
/// `plain_material` pass answering the game entry its part draws in, and
/// the debug colourings' plain entries, on the game's vertex layout.
pub struct CePlainFallback {
    plain: PlainMaterial,
    /// The game entry it answers (`ce structure lightmap`, `ce opaque`,
    /// the sky's `ce transparent`).
    entry: EntryName,
    layout: VertexLayoutId,
    /// The game entry's pass state, in place of the plain pass's (a sky's
    /// draws neither test nor write depth).
    state: Option<PassState>,
    /// The layer a transparent fallback sorts in (its shader's slot).
    sort_layer: SortLayer,
}

impl CePlainFallback {
    /// A fallback answering `entry` on `layout`, textured with `base` when
    /// the material's base map decoded.
    pub fn new(entry: EntryName, layout: VertexLayoutId, base: Option<&Arc<Image>>) -> Self {
        let mut plain = PlainMaterial::new(if base.is_some() { [1.0; 4] } else { UNTEXTURED });
        plain.texture = base.map(image_texture);
        Self { plain, entry, layout, state: None, sort_layer: SortLayer::NORMAL }
    }

    /// The same fallback alpha-blended over what is behind it, as the object
    /// view's plain draw blends a transparent part, sorting in `layer`
    /// (a transparent shader's slot): no depth write, an untextured one
    /// half see-through.
    pub fn blended(mut self, layer: SortLayer) -> Self {
        if self.plain.texture.is_none() {
            self.plain.color[3] = 0.5;
        }
        self.sort_layer = layer;
        self.with_state(|state| {
            state.blend[0] = BlendKey::new(Some(wgpu::BlendState::ALPHA_BLENDING));
            state.depth_write = false;
        })
    }

    /// The same fallback drawn with `change` applied to its pass state.
    pub fn with_state(mut self, change: impl FnOnce(&mut PassState)) -> Self {
        let mut state = self.plain.pass(MATERIAL, VertexKind::World).map(|pass| pass.state).unwrap_or_default();
        change(&mut state);
        self.state = Some(state);
        self
    }

    /// The plain entry `entry` stands for: its own for a plain one, the
    /// textured fill for the game entry.
    fn plain_entry(&self, entry: EntryName) -> Option<EntryName> {
        if entry == self.entry {
            Some(MATERIAL)
        } else if entry.0.starts_with("plain_") {
            Some(entry)
        } else {
            None
        }
    }
}

impl MaterialPasses for CePlainFallback {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let plain = self.plain_entry(entry)?;
        let pass = self.plain.pass(plain, vertex)?;
        let state = if entry == self.entry { self.state.clone().unwrap_or(pass.state) } else { pass.state };
        Some(PassRef { layout: self.layout, state, ..pass })
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.plain_entry(entry).map_or_else(Vec::new, |plain| self.plain.textures(plain))
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        self.plain_entry(entry).map_or_else(Vec::new, |plain| self.plain.uniforms(plain))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.plain.stage(id)
    }

    fn sort_layer(&self) -> SortLayer {
        self.sort_layer
    }
}
