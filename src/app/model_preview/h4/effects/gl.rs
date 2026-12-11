//! What Halo 4's effect systems share on the GPU: each draws through its
//! material's translated passes, reading its per-element state from a
//! buffer texture (`StructuredBuffer` in the game), with the material's
//! textures and the frame's constants. Particles (`h4_particle_pass`) and
//! light volumes (`h4_light_volume_pass`) set their own constants over
//! these.

use eframe::glow::{self, HasContext};
use std::collections::HashMap;
use std::sync::Arc;

use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::gen3::shaders::{Gen3Pass, Gen3Value, Gen3Values};
use crate::app::model_preview::gl::buffer::slice_bytes;
use crate::app::model_preview::gl::texture::{
    SamplerFallbacks, bind_sampler, gl_format, signed_bytes, upload_solid,
};
use crate::app::model_preview::gl::program::Linked;
use crate::app::model_preview::h4::materials::H4EffectMaterial;
use crate::app::model_preview::h4::materials::submit::blend_constant;
use blam_tags::material::MaterialAlphaBlendMode;
use crate::app::model_preview::{frame::ModelGpuFrame, materials::TextureImage};
use crate::core::hlsl::parse::{Scalar, TextureKind, Type};

/// What a Halo 4 effect pass (a tracer, a light volume, a particle system)
/// draws with: the slot's effect GL, the frame, the scene's depth for the
/// soft fade, the targets' size, the map a missing sampler reads, and the
/// object the effect hangs on.
pub(in crate::app::model_preview) struct H4EffectCx<'a> {
    pub(in crate::app::model_preview) gl: &'a glow::Context,
    pub(in crate::app::model_preview) state: &'a mut H4EffectGl,
    pub(in crate::app::model_preview) frame: &'a ModelGpuFrame,
    pub(in crate::app::model_preview) depth: Option<glow::NativeTexture>,
    pub(in crate::app::model_preview) size: [i32; 2],
    pub(in crate::app::model_preview) placeholder: Option<glow::NativeTexture>,
    pub(in crate::app::model_preview) object: u8,
}

/// What every effect draw of one sprite shares: an [`H4EffectCx`] but its
/// slot's effect GL and its object.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct H4EffectFrame<'a> {
    pub(in crate::app::model_preview) gl: &'a glow::Context,
    pub(in crate::app::model_preview) frame: &'a ModelGpuFrame,
    pub(in crate::app::model_preview) depth: Option<glow::NativeTexture>,
    pub(in crate::app::model_preview) size: [i32; 2],
    pub(in crate::app::model_preview) placeholder: Option<glow::NativeTexture>,
}

impl<'a> H4EffectFrame<'a> {
    /// The draw of an effect on `object`, through `state`.
    pub(in crate::app::model_preview) fn cx<'s>(
        self,
        state: &'s mut H4EffectGl,
        object: u8,
    ) -> H4EffectCx<'s>
    where
        'a: 's,
    {
        H4EffectCx {
            gl: self.gl,
            state,
            frame: self.frame,
            depth: self.depth,
            size: self.size,
            placeholder: self.placeholder,
            object,
        }
    }
}

/// An effect draw's packed states and the buffer sampler they go through.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct EffectStates<'a, const WORDS: usize> {
    pub(in crate::app::model_preview) buffer: &'a str,
    pub(in crate::app::model_preview) states: &'a [[u32; WORDS]],
}

/// An effect's material with its per-draw function values
/// ([`material_functions`]).
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct MaterialValues<'a> {
    pub(in crate::app::model_preview) material: &'a H4EffectMaterial,
    pub(in crate::app::model_preview) functions: &'a Gen3Values,
}

/// The GL a slot keeps for its Halo 4 effects: programs by pass, textures
/// by material and sampler, and the buffer the states go through.
#[derive(Default)]
pub(in crate::app::model_preview) struct H4EffectGl {
    /// By the pass's address, each entry holding the pass itself: the held
    /// `Arc` keeps that address from being reused by another pass after a
    /// reload while the program is still cached.
    programs: HashMap<usize, (Arc<Gen3Pass>, Option<Linked>)>,
    /// By material ([`H4EffectMaterial::id`], handed out once per resolve,
    /// so never reused), then by sampler name, so a draw looks one up by
    /// `&str` without building a key.
    textures: HashMap<u64, HashMap<String, Option<glow::NativeTexture>>>,
    buffer: Option<(glow::NativeBuffer, glow::NativeTexture)>,
    /// `mesh_vertices`: a particle model's strip, 20 bytes a vertex.
    mesh: Option<(glow::NativeBuffer, glow::NativeTexture)>,
    vertex_array: Option<glow::NativeVertexArray>,
    /// The cube, volume and array a sampler of that kind reads where its
    /// map did not upload, made the first time a draw binds textures (the
    /// 2D one is the renderer's placeholder).
    fallbacks: Option<SamplerFallbacks>,
    /// Why a pass did not link, once each, for the panel's notes
    /// ([`Self::failures`]): its effect draws nothing.
    failures: Vec<String>,
}

impl H4EffectGl {
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn clear(&mut self, gl: &glow::Context) {
        unsafe {
            for linked in self.programs.drain().filter_map(|(_, (_, known))| known) {
                gl.delete_program(linked.program);
            }
            let textures = self.textures.drain().flat_map(|(_, by_name)| by_name.into_values());
            for texture in textures.flatten() {
                gl.delete_texture(texture);
            }
            self.failures.clear();
            if let Some(made) = self.fallbacks.take() {
                for texture in [made.cube, made.volume, made.array].into_iter().flatten() {
                    gl.delete_texture(texture);
                }
            }
        }
    }

    /// Why each pass that did not link failed, since the slot's geometry
    /// came: the renderer notes them every frame, as the effects stay
    /// missing.
    pub(in crate::app::model_preview) fn failures(&self) -> &[String] {
        &self.failures
    }

    /// The fallbacks for every sampler kind: `placeholder` for a 2D map, a
    /// black cube and volume as the object binder's, and a white
    /// one-layer array that reads as the 2D placeholder does.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn fallbacks(
        &mut self,
        gl: &glow::Context,
        placeholder: Option<glow::NativeTexture>,
    ) -> SamplerFallbacks {
        let made = *self.fallbacks.get_or_insert_with(|| unsafe {
            SamplerFallbacks {
                flat: None,
                cube: upload_solid(gl, glow::TEXTURE_CUBE_MAP, [0, 0, 0, 255]),
                volume: upload_solid(gl, glow::TEXTURE_3D, [0, 0, 0, 255]),
                array: upload_solid(gl, glow::TEXTURE_2D_ARRAY, [255; 4]),
            }
        });
        SamplerFallbacks {
            flat: placeholder,
            ..made
        }
    }

    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn program(
        &mut self,
        gl: &glow::Context,
        pass: &Arc<Gen3Pass>,
    ) -> Option<glow::NativeProgram> {
        let key = Arc::as_ptr(pass) as usize;
        if let Some((_, known)) = self.programs.get(&key) {
            return known.as_ref().map(|linked| linked.program);
        }
        let stages = [
            (glow::VERTEX_SHADER, pass.vertex.as_str()),
            (glow::FRAGMENT_SHADER, pass.pixel.as_str()),
        ];
        let linked = match unsafe { crate::app::model_preview::gl::link::link(gl, &stages, &[]) } {
            Ok(linked) => Some(linked),
            Err(error) => {
                let note = format!("a Halo 4 effect pass did not link: {error}");
                if !self.failures.contains(&note) {
                    self.failures.push(note);
                }
                None
            }
        };
        self.programs.insert(key, (Arc::clone(pass), linked.map(Linked::new)));
        linked
    }

    /// Set the float uniform, or struct member, `name` to `value`: one to
    /// four components.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn set_floats(
        &mut self,
        gl: &glow::Context,
        pass: &Gen3Pass,
        name: &str,
        value: &[f32],
    ) {
        unsafe {
            let location = self.location(gl, pass, name);
            match value.len() {
                1 => gl.uniform_1_f32(location.as_ref(), value[0]),
                2 => gl.uniform_2_f32_slice(location.as_ref(), value),
                3 => gl.uniform_3_f32_slice(location.as_ref(), value),
                _ => gl.uniform_4_f32_slice(location.as_ref(), value),
            }
        }
    }

    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn location(
        &mut self,
        gl: &glow::Context,
        pass: &Gen3Pass,
        name: &str,
    ) -> Option<glow::NativeUniformLocation> {
        // Only a pass `program` cached is found, and that entry holds the
        // pass, so its address names no other pass.
        let key = pass as *const Gen3Pass as usize;
        unsafe { self.programs.get(&key)?.1.as_ref()?.location(gl, name) }
    }

    /// A sampler's bitmap: a texture array of all its images where the pass
    /// samples an array.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn texture(
        &mut self,
        gl: &glow::Context,
        material: &H4EffectMaterial,
        uniform: &str,
        kind: TextureKind,
    ) -> Option<glow::NativeTexture> {
        let key = material.id;
        if let Some(known) = self.textures.get(&key).and_then(|by_name| by_name.get(uniform)) {
            return *known;
        }
        let texture = material
            .textures
            .iter()
            .find(|texture| texture.uniform == uniform);
        let uploaded = texture.and_then(|texture| unsafe {
            // MIP-RULE: the bitmap's stored levels (its `mips`, else its
            // decode's), up to one cut short; `mip_below`'s chain (the wgpu
            // side's rule) only for an image no bitmap stores, never the
            // driver's.
            let levels = match crate::app::model_preview::gl::texture::upload_levels(&texture.image, texture.mips.as_deref()) {
                Some(levels) => Some(levels),
                None => crate::app::model_preview::gl::texture::generated_mips(&texture.image).map(std::borrow::Cow::Owned),
            };
            if kind == TextureKind::FlatArray {
                let layers: Vec<&Image> = if texture.frames.is_empty() {
                    vec![&*texture.image]
                } else {
                    texture.frames.iter().map(|image| &**image).collect()
                };
                upload_array(gl, &layers, texture.texels, texture.sampler, texture.mips.as_deref())
            } else {
                crate::app::model_preview::gl::texture::upload_image_linear(
                    gl,
                    &texture.image,
                    texture.texels,
                    levels.as_deref(),
                    texture.sampler,
                )
            }
        });
        self.textures
            .entry(key)
            .or_default()
            .insert(uniform.to_owned(), uploaded);
        uploaded
    }

    /// `bytes`, a word to a texel of an `R32UI` buffer texture, through
    /// `slot`'s buffer, which it makes the first time.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn upload_words(
        gl: &glow::Context,
        slot: &mut Option<(glow::NativeBuffer, glow::NativeTexture)>,
        bytes: &[u8],
    ) -> Option<glow::NativeTexture> {
        unsafe {
            if slot.is_none() {
                let buffer = gl.create_buffer().ok()?;
                let texture = gl.create_texture().ok()?;
                *slot = Some((buffer, texture));
            }
            let (buffer, texture) = (*slot)?;
            gl.bind_buffer(glow::TEXTURE_BUFFER, Some(buffer));
            gl.buffer_data_u8_slice(glow::TEXTURE_BUFFER, bytes, glow::STREAM_DRAW);
            gl.bind_texture(glow::TEXTURE_BUFFER, Some(texture));
            gl.tex_buffer(glow::TEXTURE_BUFFER, glow::R32UI, Some(buffer));
            gl.bind_buffer(glow::TEXTURE_BUFFER, None);
            Some(texture)
        }
    }

    /// Ready `material`'s pass to draw into the bound light target: its
    /// program, its blend, the depth test without writes, no culling and
    /// colour only. None when the pass does not link.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn begin(
        &mut self,
        gl: &glow::Context,
        material: &H4EffectMaterial,
    ) -> Option<()> {
        unsafe {
            let program = self.program(gl, &material.pass)?;
            if self.vertex_array.is_none() {
                self.vertex_array = gl.create_vertex_array().ok();
            }
            gl.bind_vertex_array(self.vertex_array);
            gl.use_program(Some(program));
            set_blend(gl, material.blend_mode);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(false);
            // `double-sided` turns culling off; a facing quad has nothing to
            // cull [inferred: the rest draw with the transparents' culling,
            // none here].
            gl.disable(glow::CULL_FACE);
            gl.color_mask(true, true, true, false);
        }
        Some(())
    }

    /// Upload `states.states` and bind every sampler the pass reads: the
    /// states as `states.buffer`, a particle model's strip as
    /// `mesh_vertices`, the scene's `depth` copy, and the material's maps.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn bind_textures<const WORDS: usize>(
        &mut self,
        gl: &glow::Context,
        material: &H4EffectMaterial,
        states: EffectStates<'_, WORDS>,
        mesh: Option<&[[u32; 5]]>,
        depth: Option<glow::NativeTexture>,
        placeholder: Option<glow::NativeTexture>,
    ) -> Option<()> {
        let EffectStates { buffer, states } = states;
        unsafe {
            let uploaded = Self::upload_words(gl, &mut self.buffer, slice_bytes(states))?;
            let mesh = match mesh {
                Some(mesh) => Some(Self::upload_words(gl, &mut self.mesh, slice_bytes(mesh))?),
                None => None,
            };
            let fallbacks = self.fallbacks(gl, placeholder);
            let pass = &*material.pass;
            for (unit, (name, kind)) in pass.textures.iter().enumerate() {
                gl.active_texture(glow::TEXTURE0 + unit as u32);
                match name.as_str() {
                    name if name == buffer => gl.bind_texture(glow::TEXTURE_BUFFER, Some(uploaded)),
                    "mesh_vertices" if mesh.is_some() => {
                        gl.bind_texture(glow::TEXTURE_BUFFER, mesh)
                    }
                    "psDepthSampler_texture" => {
                        gl.bind_texture(glow::TEXTURE_2D, depth.or(placeholder))
                    }
                    _ => {
                        let texture = self.texture(gl, material, name, *kind);
                        bind_sampler(gl, *kind, texture, fallbacks);
                    }
                }
                let location = self.location(gl, pass, name);
                gl.uniform_1_i32(location.as_ref(), unit as i32);
            }
        }
        Some(())
    }

    /// Set `name`, of type `ty`, to what every effect gives it: the view's
    /// matrices and constants, the blend, the depth fade's terms, then the
    /// material's `functions` and baked values. False when none of them
    /// knows it.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn set_shared_uniform(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        material: MaterialValues<'_>,
        name: &str,
        ty: &Type,
        size: [i32; 2],
    ) -> bool {
        let MaterialValues {
            material,
            functions,
        } = material;
        let pass = &*material.pass;
        unsafe {
            let location = self.location(gl, pass, name);
            if crate::app::model_preview::h4::pass_hooks::set_h4_matrix(gl, location.as_ref(), frame, name) {
                return true;
            }
            let Some(value) = shared_value(frame, material, functions, name, size) else {
                return false;
            };
            // A float the game hands a `uint` register is not one of ours.
            if !matches!(
                (ty, &value),
                (Type::Vector(Scalar::Uint, _), Gen3Value::Floats(_))
            ) {
                crate::app::model_preview::gen3::pipeline::set_value(gl, location.as_ref(), ty, &value);
            }
            true
        }
    }

    /// Put the texture units and blending back as the other stages expect
    /// them. An opaque material's `set_blend` turned blending off, and the
    /// sprite run enables it only once, in `begin_sprites`; the shared draws
    /// after this one set their blend function but never enable it again.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn end(&self, gl: &glow::Context) {
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_BUFFER, None);
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, None);
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
        }
    }
}

/// `k_maxRowsPerInstance` and `k_maxRowsPerStrip`: the rows of a tracer's or
/// light volume's strip.
pub(in crate::app::model_preview) const ROWS_PER_STRIP: usize = 8;

/// A tracer's or light volume's strip rows: its profiles fill the buffer in
/// strip order, so row `n` of the strip is buffer row `n`.
pub(in crate::app::model_preview) fn strip_rows() -> [f32; ROWS_PER_STRIP] {
    std::array::from_fn(|row| row as f32)
}

/// What a state-strip effect (a tracer, a light volume) draws: its packed
/// states, its overall state's uniform and the members `each_member` hands
/// over in `SetMaterialState`'s order, its strip's uniform and that
/// strip's first row, and its instanced triangle strip.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct StateEffect<'a, const WORDS: usize> {
    pub(in crate::app::model_preview) states: EffectStates<'a, WORDS>,
    pub(in crate::app::model_preview) overall: &'a str,
    pub(in crate::app::model_preview) each_member: EachMember<'a>,
    pub(in crate::app::model_preview) strip: [&'a str; 2],
    pub(in crate::app::model_preview) vertices: i32,
    pub(in crate::app::model_preview) instances: i32,
}

/// Hands each member of an effect's overall state, by name, to the visitor
/// it is given.
pub(in crate::app::model_preview) type EachMember<'a> = &'a dyn Fn(&mut dyn FnMut(&'static str, &[f32]));

/// Draw a state-strip effect through `material` into the bound light
/// target: begin, bind its states and maps, then each of the pass's
/// uniforms in order (the overall state, the strip, then what `own` sets of
/// the effect's own, else what every effect gives), draw, and end. A pass
/// that does not bind ends as a drawn one does.
///
/// # Safety
///
/// The context must be current on this thread, and the GL names used made in it.
pub(in crate::app::model_preview) unsafe fn draw_state_effect<const WORDS: usize>(
    cx: &mut H4EffectCx<'_>,
    material: &H4EffectMaterial,
    effect: StateEffect<'_, WORDS>,
    mut own: impl FnMut(&glow::Context, &mut H4EffectGl, &Gen3Pass, &str) -> bool,
) {
    let H4EffectCx {
        gl,
        ref mut state,
        frame,
        depth,
        size,
        placeholder,
        object,
    } = *cx;
    let pass = &*material.pass;
    unsafe {
        if state.begin(gl, material).is_none() {
            return;
        }
        if state
            .bind_textures(gl, material, effect.states, None, depth, placeholder)
            .is_none()
        {
            // `begin` has set the effect's blend, mask and culling: put them
            // back as a drawn one does, as the particle pass does.
            state.end(gl);
            return;
        }
        let functions = material_functions(frame, material, object);
        let [strip, first_row] = effect.strip;
        for (name, ty) in &pass.uniforms {
            match name.as_str() {
                name if name == effect.overall => {
                    (effect.each_member)(&mut |member, value| {
                        state.set_floats(gl, pass, member, value);
                    });
                }
                name if name == strip => {
                    let location = state.location(gl, pass, first_row);
                    gl.uniform_1_f32_slice(location.as_ref(), &strip_rows());
                }
                name if own(gl, state, pass, name) => {}
                _ => {
                    if state.location(gl, pass, name).is_none() && !matches!(ty, Type::Named(_)) {
                        continue;
                    }
                    let values = MaterialValues { material, functions: &functions };
                    state.set_shared_uniform(gl, frame, values, name, ty, size);
                }
            }
        }
        gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, effect.vertices, effect.instances);
        state.end(gl);
    }
}

/// The material's per-draw function values for `object`'s draw.
pub(in crate::app::model_preview) fn material_functions(
    frame: &ModelGpuFrame,
    material: &H4EffectMaterial,
    object: u8,
) -> Gen3Values {
    let drawn = crate::app::model_preview::h4::materials::submit::DrawnObject {
        values: frame.function_values_of_object(object),
        time: frame.time,
        owner: object,
    };
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    material.submit.draw_values(
        crate::app::model_preview::h4::materials::submit::H4Draw::Lit,
        &drawn,
        identity,
    )
}

/// What every effect's constant `name` is, before the material's own.
fn shared_value(
    frame: &ModelGpuFrame,
    material: &H4EffectMaterial,
    functions: &Gen3Values,
    name: &str,
    size: [i32; 2],
) -> Option<Gen3Value> {
    let floats = |value: [f32; 4]| Some(Gen3Value::Floats(value));
    let camera = &frame.camera;
    let eye = if camera.perspective > 0.0 {
        1.0 / camera.perspective
    } else {
        1.0e5
    };
    let mode = material.blend_mode;
    match name {
        "vs_hiddenFromCompilerNaN" => floats([f32::NAN, 0.0, 0.0, f32::NAN]),
        // No level: no atmosphere, no fog.
        "s_atmosphere_fog_enable" | "s_atmosphere_fog_light_enable" => Some(Gen3Value::Integer(0)),
        name if name.starts_with("s_atmosphere_constant_") => floats([0.0; 4]),
        // `SetAlphaBlendShaderConstants` (X360 0x82BC8728, the effect build's
        // copy) sets the same z and w as the materials'.
        "vs_material_blend_constant" => floats(blend_constant(mode)),
        "vs_bungie_exposure" => crate::app::model_preview::h4::lighting::h4_frame_value("ps_view_exposure"),
        "vs_bungie_additive_scale_and_exposure" => {
            crate::app::model_preview::h4::lighting::h4_frame_value("ps_view_self_illum_exposure")
        }
        // The option's index, which `BLEND_MODE_<mode>` defines.
        "vs_alpha_blend_mode" | "ps_alpha_blend_mode" => floats([f32::from(mode as u8), 0.0, 0.0, 0.0]),
        "ps_tiling_vpos_offset" => floats([0.0; 4]),
        // `ComputeDepthFade(fragpos · z)`: whole pixels.
        "psDepthConstants" => floats([0.0, 0.0, 1.0, 0.0]),
        crate::app::model_preview::h4::shield::DEPTH_DECODE => floats([
            camera.depth_scale * camera.depth_map[0],
            camera.depth_map[1],
            camera.perspective,
            eye,
        ]),
        crate::app::model_preview::h4::shield::WORLD_SCALE => floats([camera.scale; 4]),
        other => crate::app::model_preview::h4::lighting::h4_frame_values(frame, other, size, 0.0)
            .or_else(|| functions.get(other).cloned())
            .or_else(|| material.values.get(other).cloned()),
    }
}

/// Every image as a layer of one texture array, all of the first's size,
/// in the format [`upload_image_linear`] gives one image. None when any
/// layer is not a whole flat image of that size: skipping one would shift
/// every later layer down an index.
///
/// [`upload_image_linear`]: crate::app::model_preview::gl::texture::upload_image_linear
///
/// # Safety
///
/// The context must be current on this thread, and the GL names used made in it.
unsafe fn upload_array(
    gl: &glow::Context,
    layers: &[&Image],
    texels: crate::app::model_preview::common::image::ImageTexels,
    sampler: Option<crate::app::model_preview::common::image::Sampler>,
    mips: Option<&[Image]>,
) -> Option<glow::NativeTexture> {
    let flats: Vec<&TextureImage> = layers
        .iter()
        .map(|image| match image {
            Image::Flat(image) => Some(image),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let first = flats.first()?;
    let (width, height) = (first.width, first.height);
    if width == 0
        || height == 0
        || flats.iter().any(|image| {
            image.width != width
                || image.height != height
                || image.rgba.len() != (width * height * 4)
        })
    {
        return None;
    }
    let (format, kind) = gl_format(texels);
    // MIP-RULE: each layer's stored levels (a lone layer's `mips`, else
    // what each decode registered), as many as every layer has whole: an
    // array has one level count, and `EffectMap` takes the same.
    // `mip_below`'s chain per layer (the wgpu side's rule) only where a
    // layer is an image no bitmap stores, never the driver's.
    let given = |at: usize| if at == 0 && layers.len() == 1 { mips } else { None };
    let stored: Option<Vec<_>> = layers
        .iter()
        .enumerate()
        .map(|(at, image)| crate::app::model_preview::gl::texture::upload_levels(image, given(at)))
        .collect();
    let count = stored.as_ref().map(|levels| levels.iter().map(|levels| levels.len()).min().unwrap_or(0));
    let mut chains: Vec<Vec<(Vec<u8>, usize, usize)>> = Vec::with_capacity(flats.len());
    for (at, image) in flats.iter().enumerate() {
        let mut chain = vec![(image.rgba.to_vec(), width, height)];
        match (&stored, count) {
            (Some(stored), Some(count)) => chain.extend(stored[at].iter().take(count).filter_map(|level| match level {
                Image::Flat(level) => Some((level.rgba[..level.width * level.height * 4].to_vec(), level.width, level.height)),
                _ => None,
            })),
            _ => {
                while let Some(next) = chain
                    .last()
                    .filter(|(_, w, h)| *w > 1 || *h > 1)
                    .map(|(rgba, w, h)| crate::app::model_preview::gl::texture::mip_below(rgba, *w, *h))
                {
                    chain.push(next);
                }
            }
        }
        chains.push(chain);
    }
    unsafe {
        let texture = gl.create_texture().ok()?;
        gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(texture));
        for level in 0..chains[0].len() {
            let (_, w, h) = chains[0][level];
            let mut rgba = Vec::with_capacity(flats.len() * w * h * 4);
            for chain in &chains {
                rgba.extend_from_slice(&signed_bytes(&chain[level].0, texels));
            }
            gl.tex_image_3d(glow::TEXTURE_2D_ARRAY, level as i32, format as i32, w as i32, h as i32, flats.len() as i32, 0, glow::RGBA, kind, glow::PixelUnpackData::Slice(Some(&rgba)));
        }
        gl.tex_parameter_i32(glow::TEXTURE_2D_ARRAY, glow::TEXTURE_MAX_LEVEL, (chains[0].len() - 1) as i32);
        gl.tex_parameter_i32(
            glow::TEXTURE_2D_ARRAY,
            glow::TEXTURE_MIN_FILTER,
            glow::LINEAR_MIPMAP_LINEAR as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D_ARRAY,
            glow::TEXTURE_MAG_FILTER,
            glow::LINEAR as i32,
        );
        if let Some(sampler) = sampler {
            crate::app::model_preview::gl::texture::gen3_apply_sampler(
                gl,
                glow::TEXTURE_2D_ARRAY,
                sampler,
            );
        }
        gl.bind_texture(glow::TEXTURE_2D_ARRAY, None);
        Some(texture)
    }
}

/// `set_alpha_blend_mode_custom_device_no_cache` (X360 0x82BCCEC8): the
/// colour's source factor, destination factor and equation, or none with
/// blending off (`opaque` and `opaque_alpha_blend`). `double_multiply` is
/// a packed blend state, 0x070E0408: its colour half is DESTCOLOR and
/// SRCCOLOR added. The other packed states (shadow mask, constant, forge
/// lightmap, replace) draw as `alpha_blend`, as `alpha_blend_max`'s colour does.
fn effect_blend(mode: MaterialAlphaBlendMode) -> Option<(u32, u32, u32)> {
    use MaterialAlphaBlendMode as Mode;
    Some(match mode {
        Mode::Opaque | Mode::OpaqueAlphaBlend => return None,
        Mode::Additive | Mode::AlphaBlendAdditiveTransparent => (glow::ONE, glow::ONE, glow::FUNC_ADD),
        Mode::Multiply => (glow::DST_COLOR, glow::ZERO, glow::FUNC_ADD),
        Mode::DoubleMultiply => (glow::DST_COLOR, glow::SRC_COLOR, glow::FUNC_ADD),
        Mode::PreMultipliedAlpha | Mode::MultiplyAdd => (glow::ONE, glow::ONE_MINUS_SRC_ALPHA, glow::FUNC_ADD),
        Mode::Maximum => (glow::ONE, glow::ONE, glow::MAX),
        Mode::AddSrcTimesDstAlpha => (glow::DST_ALPHA, glow::ONE, glow::FUNC_ADD),
        Mode::AddSrcTimesSrcAlpha => (glow::SRC_ALPHA, glow::ONE, glow::FUNC_ADD),
        Mode::InvAlphaBlend => (glow::ONE_MINUS_SRC_ALPHA, glow::SRC_ALPHA, glow::FUNC_ADD),
        Mode::Minimum => (glow::ONE, glow::ONE, glow::MIN),
        Mode::RevSubtract => (glow::ONE, glow::ONE, glow::FUNC_REVERSE_SUBTRACT),
        Mode::AlphaBlend
        | Mode::MotionBlurStatic
        | Mode::MotionBlurInhibit
        | Mode::ApplyShadowIntoShadowMask
        | Mode::AlphaBlendConstant
        | Mode::OverdrawApply
        | Mode::WetScreenEffect
        | Mode::ForgeLightmap
        | Mode::ForgeLightmapInv
        | Mode::ReplaceAllChannels
        | Mode::AlphaBlendMax => (glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::FUNC_ADD),
    })
}

/// # Safety
///
/// The context must be current on this thread, and the GL names used made in it.
unsafe fn set_blend(gl: &glow::Context, mode: MaterialAlphaBlendMode) {
    unsafe {
        gl.enable(glow::BLEND);
        let Some((source, destination, equation)) = effect_blend(mode) else {
            gl.disable(glow::BLEND);
            return;
        };
        gl.blend_equation(equation);
        gl.blend_func(source, destination);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine's states (X360 0x82BCCEC8): `opaque_alpha_blend` draws with
    /// blending off as `opaque` does, and `double_multiply`'s packed state
    /// multiplies both ways rather than blending by alpha.
    #[test]
    fn effects_blend_as_the_engine_sets_each_mode() {
        use MaterialAlphaBlendMode as Mode;
        assert_eq!(effect_blend(Mode::Opaque), None);
        assert_eq!(effect_blend(Mode::OpaqueAlphaBlend), None, "opaque_alpha_blend");
        assert_eq!(
            effect_blend(Mode::DoubleMultiply),
            Some((glow::DST_COLOR, glow::SRC_COLOR, glow::FUNC_ADD)),
            "double_multiply"
        );
        assert_eq!(
            effect_blend(Mode::MultiplyAdd),
            effect_blend(Mode::PreMultipliedAlpha),
            "multiply_add sets pre_multiplied_alpha's state"
        );
        assert_eq!(
            effect_blend(Mode::AlphaBlend),
            Some((glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::FUNC_ADD))
        );
        assert_eq!(
            effect_blend(Mode::Minimum),
            Some((glow::ONE, glow::ONE, glow::MIN)),
            "minimum"
        );
        assert_eq!(
            effect_blend(Mode::RevSubtract),
            Some((glow::ONE, glow::ONE, glow::FUNC_REVERSE_SUBTRACT)),
            "revsubtract"
        );
    }
}
