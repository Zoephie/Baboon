//! A dx9 pass: its blend, depth, cull, textures and constants, and the pass as drawn.

use super::animation::Dx9AnimatedTint;
use super::animation::{
    Dx9AnimatedRow, Dx9Animation, Dx9Clock, PassAnimation, PassVisibility, animated_vector,
};
use super::globals::fill_components;
use super::{DX9_TEXTURE_ROWS, Dx9VertexStage, Image, SamplerKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Dx9BlendFactor {
    Zero,
    One,
    SrcColor,
    OneMinusSrcColor,
    SrcAlpha,
    OneMinusSrcAlpha,
    DstColor,
    OneMinusDstColor,
    DstAlpha,
    OneMinusDstAlpha,
    SrcAlphaSaturate,
    ConstantColor,
    OneMinusConstantColor,
    ConstantAlpha,
    OneMinusConstantAlpha,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Dx9BlendEquation {
    Add,
    Subtract,
    ReverseSubtract,
    Min,
    Max,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app) struct Dx9Blend {
    pub(in crate::app) equation: Dx9BlendEquation,
    pub(in crate::app) source: Dx9BlendFactor,
    pub(in crate::app) destination: Dx9BlendFactor,
    /// ARGB as stored, for the `constant` factors.
    pub(in crate::app) constant: [u8; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Dx9Compare {
    Never,
    Less,
    Equal,
    LessOrEqual,
    Greater,
    NotEqual,
    GreaterOrEqual,
    Always,
}

/// Which faces a pass draws.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::app) enum Dx9Cull {
    /// As the preview's Render Backfaces has it.
    #[default]
    Frame,
    Back,
    Front,
    /// Both sides, whatever Render Backfaces says.
    None,
}

/// The default tests nothing and writes nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::app) struct Dx9Depth {
    /// `None` turns the depth test off.
    pub(in crate::app) compare: Option<Dx9Compare>,
    pub(in crate::app) write: bool,
}

/// One texture unit of a pass: its slot, its shape, and what it is bound to.
#[derive(Debug, Clone)]
pub(crate) struct Dx9DrawTexture {
    pub(crate) slot: u32,
    pub(crate) kind: SamplerKind,
    pub(crate) source: Dx9TextureSource,
    /// The levels the map's bitmap stores past it (Halo 2's `h2_stored_mips`): empty for a
    /// bitmap built without mips; `None` to take the ones its decode registered
    /// (`materials::stored_levels`, Halo CE's), and only an image no bitmap stores gets a
    /// generated chain (MIP-RULE).
    pub(crate) mips: Option<std::sync::Arc<[Image]>>,
    /// The stage's own address modes U, V, W from its pass (Halo 2's
    /// `address state[0]`), which MCC sets on the stage's sampler for every
    /// pass (`rasterizer_dx11_shader_submit_new.cpp`, halo2_mcc_tool
    /// `sub_B1AB70` → `sub_B23320(stage, 1..3, …)`); `None` keeps the
    /// bitmap's own.
    pub(crate) address: Option<[Dx9Address; 3]>,
}

/// A pass texture stage's address mode (`shader_texture_state_address_state`'s
/// options `wrap`, `mirror`, `clamp`, `clamp to edge`; `border` is not
/// read: the stage keeps its bitmap's own).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dx9Address {
    Wrap,
    Mirror,
    Clamp,
}

impl Dx9Address {
    /// The option named `name`.
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "wrap" => Some(Self::Wrap),
            "mirror" => Some(Self::Mirror),
            "clamp" | "clamp to edge" => Some(Self::Clamp),
            _ => None,
        }
    }
}

/// What a pass's texture unit is bound to: one of the material's images, or
/// one of the targets and generated maps the renderer keeps.
#[derive(Debug, Clone)]
pub(crate) enum Dx9TextureSource {
    /// An image; `None` draws the unit's placeholder.
    Image(Option<std::sync::Arc<Image>>),
    /// The generated normalization cube.
    Normalization,
    /// The preview's texaccum target.
    Texaccum,
    /// A copy of the frame so far.
    FrameCopy,
    /// A white volume. A default light's radius puts a model at the middle
    /// of its falloff, which reads 1.
    Falloff,
    /// Each light's own `gel map`.
    Gel,
}

impl Dx9DrawTexture {
    /// A unit bound to `image`, or to its placeholder for none.
    pub(crate) fn image(slot: u32, kind: SamplerKind, image: Option<std::sync::Arc<Image>>) -> Self {
        Self {
            slot,
            kind,
            source: Dx9TextureSource::Image(image),
            mips: None,
            address: None,
        }
    }

    /// The image it is bound to, when it is bound to one.
    #[cfg(test)]
    pub(crate) fn bound_image(&self) -> Option<&std::sync::Arc<Image>> {
        match &self.source {
            Dx9TextureSource::Image(image) => image.as_ref(),
            _ => None,
        }
    }
}

/// A pass's fragment source, shared by the copies of its pass, and the key
/// its program is cached by, hashed once when the source is made rather than
/// on every lookup (the source runs to kilobytes, and a lookup runs per pass
/// per batch per layer every frame).
#[derive(Debug, Clone)]
pub(crate) struct Dx9Fragment {
    glsl: std::sync::Arc<str>,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    key: u64,
}

impl Dx9Fragment {
    /// The hash of the source, which the program cache keys by; the source
    /// itself settles a collision.
    #[cfg(test)]
    pub(crate) fn key(&self) -> u64 {
        self.key
    }

    pub(crate) fn glsl(&self) -> &std::sync::Arc<str> {
        &self.glsl
    }

    /// Whether `other` is this source: the same text, shared or not.
    #[cfg(test)]
    pub(crate) fn same_source(&self, other: &std::sync::Arc<str>) -> bool {
        std::sync::Arc::ptr_eq(&self.glsl, other) || *self.glsl == **other
    }
}

impl From<String> for Dx9Fragment {
    fn from(glsl: String) -> Self {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        glsl.hash(&mut hasher);
        Self {
            glsl: glsl.into(),
            key: hasher.finish(),
        }
    }
}

impl std::ops::Deref for Dx9Fragment {
    type Target = str;

    fn deref(&self) -> &str {
        &self.glsl
    }
}

/// A pass ready for the renderer: resolved, translated and decoded on the
/// worker, with no GL state yet.
#[derive(Debug, Clone)]
pub(crate) struct Dx9DrawPass {
    pub(crate) stage: Dx9VertexStage,
    /// The vertex stage's own source, where it is translated rather than
    /// written out by `stage` (`Dx9VertexStage::Decorator`).
    pub(crate) vertex_source: Option<std::sync::Arc<str>>,
    pub(crate) fragment: Dx9Fragment,
    pub(crate) blend: Option<Dx9Blend>,
    pub(crate) depth: Dx9Depth,
    /// Added to its window depth: what `rasterizer_dx9_set_decal_zbias` sets.
    pub(crate) depth_bias: f32,
    pub(crate) cull: Dx9Cull,
    /// Faded out entirely on a fully camouflaged object.
    pub(crate) hidden_by_camo: bool,
    /// Drawn only while this shows: one digit of a Halo CE numeric display.
    pub(crate) numeric: Option<std::sync::Arc<dyn PassVisibility>>,
    pub(crate) channels: [bool; 4],
    pub(crate) textures: Vec<Dx9DrawTexture>,
    /// Pixel constant registers, by register index.
    pub(crate) constants: Vec<(u32, [f32; 4])>,
    pub(crate) texture_rows: [[f32; 4]; DX9_TEXTURE_ROWS],
    pub(crate) tint_facing: [f32; 4],
    pub(crate) tint_glancing: [f32; 4],
    /// Constant components filled from the object's change colors at draw
    /// time: register, component, channel.
    pub(crate) change_colors: Vec<(u32, usize, usize)>,
    /// Constant components filled from the current light: register, component.
    pub(crate) light_colors: Vec<(u32, usize)>,
    /// Registers and components of `OBJECT active camo amount`, which holds
    /// for the object as it is drawn: plenty of passes read it with no camo on.
    pub(crate) camo_amounts: Vec<(u32, usize)>,
    /// The vectors a lightmap pass lights by. Most passes keep them in the
    /// tag, each as its pixel shader expects: some negate them.
    pub(crate) light_direct: [f32; 3],
    pub(crate) light_indirect: [f32; 3],
    /// Components of `constants` the shader animates: register, component.
    pub(in crate::app::model_preview) animated_constants: Vec<(u32, usize, Vec<Dx9Animation>)>,
    pub(in crate::app::model_preview) animated_rows: Vec<Dx9AnimatedRow>,
    /// One component of a row a stage reads as a value, and the value
    /// animations that replace it (`sub_6DE0F0`): row, component.
    pub(in crate::app::model_preview) animated_row_values: Vec<(usize, usize, Vec<Dx9Animation>)>,
    pub(in crate::app::model_preview) animated_tint_facing: Vec<Dx9AnimatedTint>,
    pub(in crate::app::model_preview) animated_tint_glancing: Vec<Dx9AnimatedTint>,
    /// Halo CE reworks its rows and a constant by its own functions.
    pub(crate) own_animation: Option<std::sync::Arc<dyn PassAnimation>>,
}

impl Dx9DrawPass {
    /// A pass with nothing bound, its stage's values and textures to fill.
    pub(in crate::app::model_preview) fn new(
        stage: Dx9VertexStage,
        fragment: impl Into<Dx9Fragment>,
        depth: Dx9Depth,
    ) -> Self {
        Self {
            stage,
            vertex_source: None,
            fragment: fragment.into(),
            blend: None,
            depth,
            depth_bias: 0.0,
            cull: Dx9Cull::Frame,
            hidden_by_camo: false,
            numeric: None,
            channels: [true; 4],
            textures: Vec::new(),
            constants: Vec::new(),
            texture_rows: [[0.0; 4]; DX9_TEXTURE_ROWS],
            tint_facing: [1.0; 4],
            tint_glancing: [1.0; 4],
            change_colors: Vec::new(),
            light_colors: Vec::new(),
            camo_amounts: Vec::new(),
            light_direct: [0.0; 3],
            light_indirect: [0.0; 3],
            animated_constants: Vec::new(),
            animated_rows: Vec::new(),
            animated_row_values: Vec::new(),
            animated_tint_facing: Vec::new(),
            animated_tint_glancing: Vec::new(),
            own_animation: None,
        }
    }

    /// Whether this pass looks different from one moment to the next.
    pub(crate) fn moves(&self) -> bool {
        self.animated_constants
            .iter()
            .flat_map(|(_, _, animations)| animations)
            .chain(self.animated_rows.iter().flat_map(|row| &row.animations))
            .chain(
                self.animated_row_values
                    .iter()
                    .flat_map(|(_, _, animations)| animations),
            )
            .chain(self.animated_tints())
            .any(Dx9Animation::moves)
            || self
                .own_animation
                .as_ref()
                .is_some_and(|animation| animation.moves())
    }

    /// Whether it moves by itself while `outputs` hold.
    pub(crate) fn moves_with(&self, outputs: &[f32; 4]) -> bool {
        self.own_animation
            .as_ref()
            .is_some_and(|animation| animation.moves_with(outputs))
    }

    /// The object functions its animations read.
    pub(crate) fn function_inputs(&self) -> impl Iterator<Item = &str> {
        let constants = self
            .animated_constants
            .iter()
            .flat_map(|(_, _, animations)| animations);
        constants
            .chain(self.animated_rows.iter().flat_map(|row| &row.animations))
            .chain(
                self.animated_row_values
                    .iter()
                    .flat_map(|(_, _, animations)| animations),
            )
            .chain(self.animated_tints())
            .flat_map(|animation| [&animation.held_input, &animation.range_input])
            .filter_map(|input| input.as_ref().map(|(name, _)| name.as_str()))
    }

    /// Whether it changes with the object's outputs.
    pub(crate) fn reads_outputs(&self) -> bool {
        self.numeric.is_some()
            || self
                .own_animation
                .as_ref()
                .is_some_and(|animation| animation.reads_outputs())
    }

    pub(crate) fn texture_rows_at(
        &self,
        clock: Dx9Clock<'_>,
        outputs: &[f32; 4],
    ) -> [[f32; 4]; DX9_TEXTURE_ROWS] {
        let mut rows = self.texture_rows;
        self.animated_rows
            .iter()
            .for_each(|row| row.apply(&mut rows, clock));
        for (row, channel, animations) in &self.animated_row_values {
            if let Some(vector) = animated_vector(animations, clock) {
                rows[*row][*channel] = vector[*channel];
            }
        }
        if let Some(animation) = &self.own_animation {
            animation.apply_rows(&mut rows, clock.time, outputs);
        }
        rows
    }

    fn animated_tints(&self) -> impl Iterator<Item = &Dx9Animation> {
        self.animated_tint_facing
            .iter()
            .chain(&self.animated_tint_glancing)
            .flat_map(|(_, animations)| animations)
    }

    pub(crate) fn tints_at(&self, clock: Dx9Clock<'_>) -> ([f32; 4], [f32; 4]) {
        let at = |mut tint: [f32; 4], animated: &[Dx9AnimatedTint]| {
            for (mask, animations) in animated {
                if let Some(vector) = animated_vector(animations, clock) {
                    fill_components(&mut tint, vector, *mask);
                }
            }
            tint
        };
        (
            at(self.tint_facing, &self.animated_tint_facing),
            at(self.tint_glancing, &self.animated_tint_glancing),
        )
    }

    /// Fill what the shader animates of `value`, the constant at `register`.
    pub(crate) fn animate_constant(
        &self,
        register: u32,
        value: &mut [f32; 4],
        clock: Dx9Clock<'_>,
    ) {
        for (animated, component, animations) in &self.animated_constants {
            if *animated == register
                && let Some(vector) = animated_vector(animations, clock)
            {
                value[*component] = vector[*component];
            }
        }
    }
}

/// One face of the cube that normalizes a vector by sampling it, in the GL
/// face order: each texel holds its own direction, packed to 0..1.
pub(crate) fn normalization_face(face: usize, size: usize) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let v = (y as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let direction = match face {
                0 => [1.0, -v, -u],
                1 => [-1.0, -v, u],
                2 => [u, 1.0, v],
                3 => [u, -1.0, -v],
                4 => [u, -v, 1.0],
                _ => [-u, -v, -1.0],
            };
            let length = direction
                .iter()
                .map(|axis: &f32| axis * axis)
                .sum::<f32>()
                .sqrt();
            for axis in direction {
                rgba.push(((axis / length * 0.5 + 0.5) * 255.0).round() as u8);
            }
            rgba.push(255);
        }
    }
    rgba
}

/// The GL version every translated shader and vertex stage declares.
pub(crate) const PASS_GLSL_VERSION: &str = "#version 330\n";

/// Reflection vectors in the game carry a scale of about 2.
pub(crate) const DX9_REFLECTION_SCALE: f32 = 2.0;

/// Rows of an identity 2D transform: `x` in even registers, `y` in odd ones.
pub(in crate::app::model_preview) fn identity_rows() -> [[f32; 4]; DX9_TEXTURE_ROWS] {
    std::array::from_fn(|row| {
        if row % 2 == 0 {
            [1.0, 0.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0, 0.0]
        }
    })
}

#[cfg(test)]
mod fragment_tests {
    use super::Dx9Fragment;

    /// One text makes one key, shared or copied; another text is another
    /// source even where it would share the key.
    #[test]
    fn a_fragment_keys_by_its_text_and_tells_another_text_apart() {
        let first = Dx9Fragment::from("void main() {}".to_owned());
        let again = Dx9Fragment::from("void main() {}".to_owned());
        let other = Dx9Fragment::from("void main() { discard; }".to_owned());
        assert_eq!(first.key(), again.key());
        assert_ne!(first.key(), other.key());
        assert!(first.same_source(again.glsl()), "an equal copy is the same source");
        assert!(first.clone().same_source(first.glsl()), "a shared one too");
        let colliding = Dx9Fragment {
            glsl: other.glsl().clone(),
            key: first.key(),
        };
        assert!(!first.same_source(colliding.glsl()), "the key alone does not make it the same");
    }
}
