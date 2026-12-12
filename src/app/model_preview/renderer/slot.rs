//! The GPU slots a preview's buffers and textures live in, least recently drawn first out.

use crate::app::model_preview::dx9::draw::sort_points;
use crate::app::model_preview::dx9::passes::{DX9_LAYER_COUNT, Dx9DrawPass};
use crate::app::model_preview::gl::buffer::slice_bytes;
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::gl::texture::{upload_dx9_image, upload_image};
use crate::app::model_preview::load::vertex_streams;
use crate::app::model_preview::particles::{sprite_maps, upload_cheap_render_texture};
use crate::app::model_preview::{
    materials::{ALL_SLOTS, DetailComposition, SLOT_COUNT}, frame::ModelGpuFrame,
    data::{RenderModelPreview, RenderModelPreviewVertex}, antennas, cloth, effects, gen3, particles,
};
use super::grid::grid_line_vertices;
use super::program::bind_preview_vertex_layout;
use eframe::glow;
use eframe::glow::HasContext as _;
use std::collections::HashMap;
use std::sync::{Arc, Weak};

/// How many UI frames a model stays on screen after it was last drawn: one
/// drawn this frame or the last is on screen, whatever order the panes
/// paint in, and its slot is never taken from it.
const ON_SCREEN_FRAMES: u64 = 1;

/// Whether a model last drawn in UI frame `drawn` is on screen at `frame`.
/// Frame 0 is no UI's (the harness, a snapshot): what only those drew is on
/// screen for none.
fn on_screen(drawn: u64, frame: u64) -> bool {
    drawn != 0 && drawn.saturating_add(ON_SCREEN_FRAMES) >= frame
}

/// The model a slot holds.
struct SlotHolder {
    geometry_id: u64,
    /// The UI frame it was last drawn in (`egui::Context::cumulative_frame_nr`),
    /// 0 if only ever drawn outside one.
    drawn: u64,
    /// Its geometry, which every open preview of it holds: once none does,
    /// the preview closed (or reloaded into another geometry id) and the
    /// slot's GPU memory goes ([`ModelSlotTable::closed`]).
    preview: Weak<RenderModelPreview>,
}

/// Which slot each model draws from: one per model on screen, made as more
/// previews show, so none ever takes another's slot while both are drawn.
/// A model no longer on screen (a hidden tab) keeps its slot until another
/// model needs one; a closed preview's slot is emptied.
///
/// A slot per model keeps two previews on screen from replacing each other's
/// upload every frame, which would re-send both models' vertices, indices
/// and textures to the GPU each time.
#[derive(Default)]
pub(super) struct ModelSlotTable {
    /// One per slot: the model it holds, none once emptied.
    slots: Vec<Option<SlotHolder>>,
}

impl ModelSlotTable {
    /// Whether a slot holds `geometry_id`.
    pub(super) fn holds(&self, geometry_id: u64) -> bool {
        self.slot_of(geometry_id).is_some()
    }

    /// The slot holding `geometry_id`, if one does.
    pub(super) fn slot_of(&self, geometry_id: u64) -> Option<usize> {
        self.slots
            .iter()
            .position(|held| held.as_ref().is_some_and(|held| held.geometry_id == geometry_id))
    }

    /// The slot for `preview`'s `geometry_id`, drawn in UI frame `frame`,
    /// and whether it must be uploaded: an empty slot, one taken from a
    /// model off screen (the one drawn longest ago), or a new slot when every
    /// slot's model is on screen.
    pub(super) fn acquire(
        &mut self,
        geometry_id: u64,
        frame: u64,
        preview: &Arc<RenderModelPreview>,
    ) -> (usize, bool) {
        let mut holder = SlotHolder {
            geometry_id,
            drawn: frame,
            preview: Arc::downgrade(preview),
        };
        if let Some(index) = self.slot_of(geometry_id) {
            // A merge (collision, physics) brings the same geometry id in a
            // new preview: the slot follows it. A snapshot's frame 0 leaves
            // it on screen.
            holder.drawn = holder.drawn.max(self.slots[index].as_ref().map_or(0, |held| held.drawn));
            self.slots[index] = Some(holder);
            return (index, false);
        }
        let empty = self.slots.iter().position(Option::is_none);
        let off_screen = || {
            self.slots
                .iter()
                .enumerate()
                .filter_map(|(index, held)| Some((index, held.as_ref()?.drawn)))
                .filter(|&(_, drawn)| !on_screen(drawn, frame))
                .min_by_key(|&(_, drawn)| drawn)
                .map(|(index, _)| index)
        };
        if let Some(index) = empty.or_else(off_screen) {
            self.slots[index] = Some(holder);
            return (index, true);
        }
        self.slots.push(Some(holder));
        (self.slots.len() - 1, true)
    }

    /// The slots whose preview closed while off screen at UI frame `frame`,
    /// emptied here: the caller lets go of what they hold on the GPU.
    pub(super) fn closed(&mut self, frame: u64) -> Vec<usize> {
        let mut closed = Vec::new();
        for (index, held) in self.slots.iter_mut().enumerate() {
            let gone = held.as_ref().is_some_and(|held| {
                held.preview.strong_count() == 0 && !on_screen(held.drawn, frame)
            });
            if gone {
                *held = None;
                closed.push(index);
            }
        }
        closed
    }

    /// Forget a slot that could not be created.
    pub(super) fn abandon(&mut self, index: usize) {
        if index + 1 == self.slots.len() {
            self.slots.pop();
        } else if let Some(held) = self.slots.get_mut(index) {
            *held = None;
        }
    }
}

/// A slot's simulations: what each carries from frame to frame, restarted
/// together when the slot takes another model.
#[derive(Default)]
pub(in crate::app::model_preview) struct SlotSimulations {
    /// Halo 2's and the gen3 games' particle systems.
    pub(in crate::app::model_preview) particles: particles::ParticleField,
    /// Reach's and Halo 4's cheap particles.
    pub(in crate::app::model_preview) cheap: particles::cheap::CheapField,
    pub(in crate::app::model_preview) strips: gen3::effects::strips::Gen3StripField,
    /// When each effect began, for Halo 2's and the gen3 games' effect parts.
    pub(in crate::app::model_preview) effect_onsets: effects::EffectOnsets,
    /// Halo 2's and the gen3 games' cloth.
    pub(in crate::app::model_preview) cloth: cloth::ClothField,
    /// Every antenna's spring.
    pub(in crate::app::model_preview) antennas: antennas::spring::AntennaSprings,
}

impl SlotSimulations {
    /// Each simulation by name, for the G-sim gate. Taken apart whole, so one
    /// added without a name here does not compile.
    #[cfg(all(test, any(target_os = "macos", windows)))]
    pub(super) fn each(&self, mut visit: impl FnMut(&str, &dyn std::fmt::Debug)) {
        let Self {
            particles,
            cheap,
            strips,
            effect_onsets,
            cloth,
            antennas,
        } = self;
        visit("particles", particles);
        visit("cheap", cheap);
        visit("strips", strips);
        visit("effect_onsets", effect_onsets);
        visit("cloth", cloth);
        visit("antennas", antennas);
    }
}

/// One model's buffers, ground grid and textures on the GPU.
pub(in crate::app::model_preview) struct ModelGpuSlot {
    /// What runs from frame to frame, restarted together.
    pub(in crate::app::model_preview) simulations: SlotSimulations,
    pub(in crate::app::model_preview) vertex_array: glow::NativeVertexArray,
    pub(super) vertex_buffer: glow::NativeBuffer,
    /// Per-vertex PRT, for Halo 2's and the gen3 games' PRT models.
    pub(super) prt_buffer: glow::NativeBuffer,
    pub(super) index_buffer: glow::NativeBuffer,
    /// The ground grid's own vertex array and buffer, built per geometry
    /// (its spacing and extent follow the model's bounds).
    pub(super) grid_vertex_array: glow::NativeVertexArray,
    pub(super) grid_vertex_buffer: glow::NativeBuffer,
    pub(super) grid_vertex_count: i32,
    /// Vertex index where the world-axis lines begin; see `grid_line_vertices`.
    pub(super) grid_axis_start: i32,
    pub(super) grid_built: bool,
    /// The `mesh_id` the buffers hold.
    pub(in crate::app::model_preview) mesh_id: Option<u64>,
    /// How many models the slot has taken, which each game's own state for
    /// the slot follows.
    pub(in crate::app::model_preview) uploads: u64,
    /// Per batch, where its transparent passes sort from.
    pub(in crate::app::model_preview) sort_points: Vec<([f32; 3], Option<usize>)>,
    /// The vertices [`Self::rewrite_vertices`] sends, kept so a moving
    /// sheet does not allocate them every frame.
    cloth_vertices: Vec<RenderModelPreviewVertex>,
    /// Where particles land: [`particle_ground`] of the uploaded mesh, found
    /// with it rather than over every vertex on every frame.
    pub(in crate::app::model_preview) particle_ground: f32,
    /// GL textures per material, in `RenderModelPreview::materials` order.
    pub(in crate::app::model_preview) materials: Vec<MaterialGlTextures>,
    /// The `textures_id` the uploaded `materials` belong to, so a reloaded
    /// model, or another model given this slot, re-uploads rather than drawing
    /// the wrong textures.
    pub(super) uploaded_textures: Option<u64>,
    /// The GL textures `materials` bind, by the image each was made from:
    /// the slots' maps, and the DX9 passes'.
    slot_pool: TexturePool<(usize, bool, bool), Arc<crate::app::model_preview::materials::Texels>>,
    pass_pool: TexturePool<usize, Arc<crate::app::model_preview::common::image::Image>>,
    /// Halo 3's and Halo 4's lens flares of `flare_geometry`: per distinct
    /// flare, then per image, each uploaded once however many markers it is
    /// on. [`Self::flare_images`] finds a flare instance's.
    flare_textures: Vec<Vec<Option<glow::NativeTexture>>>,
    /// Each flare instance's entry in `flare_textures`: the gen3 flares,
    /// then the game's own.
    flare_texture_of: Vec<usize>,
    pub(in crate::app::model_preview) gen3_textures: gen3::pipeline::Gen3SlotTextures,
    pub(in crate::app::model_preview) flare_geometry: Option<u64>,
    /// Halo 3's, ODST's, Reach's and Halo 4's flares' occlusion queries, by
    /// flare, read a frame or more late as the games read them.
    pub(in crate::app::model_preview) flare_occlusion:
        crate::app::model_preview::gl::occlusion::OcclusionQueries<glow::NativeQuery>,
    pub(in crate::app::model_preview) antenna_textures: Vec<Option<glow::NativeTexture>>,
    pub(in crate::app::model_preview) volume_textures: Vec<Option<glow::NativeTexture>>,
    /// The cheap particles' library's render texture array.
    pub(in crate::app::model_preview) cheap_texture: Option<glow::NativeTexture>,
    pub(in crate::app::model_preview) strip_textures: Vec<[Option<glow::NativeTexture>; 4]>,
    pub(in crate::app::model_preview) particle_textures: Vec<[Option<glow::NativeTexture>; 4]>,
    /// An opened decorator set's meshes and placements, for Game Shaders.
    pub(in crate::app::model_preview) decorators: Option<crate::app::model_preview::decorators::DecoratorBuffers>,
}

impl ModelGpuSlot {
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn new(
        gl: &glow::Context,
        program: glow::NativeProgram,
    ) -> Result<Self, String> {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            // Everything is made before anything is bound, and a failure
            // deletes what was made, so a slot that cannot be had leaves
            // nothing behind.
            let arrays = [gl.create_vertex_array(), gl.create_vertex_array()];
            let buffers = [
                gl.create_buffer(),
                gl.create_buffer(),
                gl.create_buffer(),
                gl.create_buffer(),
            ];
            let release = |arrays: &[Result<glow::NativeVertexArray, String>],
                           buffers: &[Result<glow::NativeBuffer, String>]| {
                gl.bind_vertex_array(None);
                gl.bind_buffer(glow::ARRAY_BUFFER, None);
                for array in arrays.iter().flatten() {
                    gl.delete_vertex_array(*array);
                }
                for buffer in buffers.iter().flatten() {
                    gl.delete_buffer(*buffer);
                }
            };
            let (
                [Ok(vertex_array), Ok(grid_vertex_array)],
                [Ok(vertex_buffer), Ok(prt_buffer), Ok(index_buffer), Ok(grid_vertex_buffer)],
            ) = (&arrays, &buffers)
            else {
                release(&arrays, &buffers);
                let error = arrays
                    .iter()
                    .filter_map(|made| made.as_ref().err())
                    .chain(buffers.iter().filter_map(|made| made.as_ref().err()))
                    .next()
                    .cloned()
                    .unwrap_or_default();
                return Err(error);
            };
            let (vertex_array, grid_vertex_array) = (*vertex_array, *grid_vertex_array);
            let (vertex_buffer, prt_buffer, index_buffer, grid_vertex_buffer) =
                (*vertex_buffer, *prt_buffer, *index_buffer, *grid_vertex_buffer);
            let layouts = (|| {
                gl.bind_vertex_array(Some(vertex_array));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(vertex_buffer));
                gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(index_buffer));
                bind_preview_vertex_layout(gl, program)?;
                gl.bind_vertex_array(None);
                gl.bind_vertex_array(Some(grid_vertex_array));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(grid_vertex_buffer));
                bind_preview_vertex_layout(gl, program)?;
                gl.bind_vertex_array(None);
                gl.bind_buffer(glow::ARRAY_BUFFER, None);
                Ok::<(), String>(())
            })();
            if let Err(error) = layouts {
                release(&arrays, &buffers);
                return Err(error);
            }
            Ok(Self {
                mesh_id: None,
                uploads: 0,
                sort_points: Vec::new(),
                cloth_vertices: Vec::new(),
                particle_ground: 0.0,
                vertex_array,
                vertex_buffer,
                prt_buffer,
                index_buffer,
                grid_vertex_array,
                grid_vertex_buffer,
                grid_vertex_count: 0,
                grid_axis_start: 0,
                grid_built: false,
                materials: Vec::new(),
                uploaded_textures: None,
                slot_pool: TexturePool::default(),
                pass_pool: TexturePool::default(),
                flare_textures: Vec::new(),
                flare_texture_of: Vec::new(),
                gen3_textures: Default::default(),
                flare_geometry: None,
                flare_occlusion: Default::default(),
                simulations: SlotSimulations::default(),
                antenna_textures: Vec::new(),
                volume_textures: Vec::new(),
                cheap_texture: None,
                strip_textures: Vec::new(),
                particle_textures: Vec::new(),
                decorators: None,
            })
        }
    }

    /// Let go of everything the slot holds for its model on the GPU (its
    /// buffers' storage, every map, its decorators and queries) and start its
    /// simulations over, keeping its vertex arrays and buffer names for the
    /// next model and its count of models taken: the preview it held closed.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn release_model(&mut self, gl: &glow::Context) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            // Through the array target, so no vertex array's index binding moves.
            for buffer in [self.vertex_buffer, self.prt_buffer, self.index_buffer, self.grid_vertex_buffer] {
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
                gl.buffer_data_size(glow::ARRAY_BUFFER, 0, glow::STATIC_DRAW);
            }
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            self.materials.clear();
            self.slot_pool.begin();
            self.slot_pool.finish(gl);
            self.pass_pool.begin();
            self.pass_pool.finish(gl);
            self.gen3_textures.release(gl);
            let sprite_maps = self
                .particle_textures
                .drain(..)
                .chain(self.strip_textures.drain(..))
                .flatten()
                .chain(self.flare_textures.drain(..).flatten())
                .chain(self.antenna_textures.drain(..))
                .chain(self.volume_textures.drain(..))
                .chain([self.cheap_texture.take()])
                .flatten();
            for texture in sprite_maps {
                gl.delete_texture(texture);
            }
            self.flare_occlusion
                .clear(&mut crate::app::model_preview::gl::occlusion::GlQueries::new(gl));
            if let Some(decorators) = self.decorators.take() {
                decorators.destroy(gl);
            }
        }
        self.mesh_id = None;
        self.uploaded_textures = None;
        self.flare_geometry = None;
        self.flare_texture_of = Vec::new();
        self.grid_built = false;
        self.grid_vertex_count = 0;
        self.grid_axis_start = 0;
        self.particle_ground = 0.0;
        self.sort_points = Vec::new();
        self.cloth_vertices = Vec::new();
        self.simulations = SlotSimulations::default();
    }

    /// Write `moved` (places, normals and, where given, binormals) over the
    /// uploaded vertices from `first` on, the rest of each vertex as loaded.
    /// A range the preview does not have (a simulation left from another
    /// model) writes nothing.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(in crate::app::model_preview) unsafe fn rewrite_vertices(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        first: usize,
        moved: impl IntoIterator<Item = cloth::MovedClothVertex, IntoIter: ExactSizeIterator>,
    ) {
        let moved = moved.into_iter();
        let Some(loaded) = frame.preview.vertices.get(first..first + moved.len()) else {
            return;
        };
        let vertices = &mut self.cloth_vertices;
        vertices.clear();
        vertices.extend_from_slice(loaded);
        for (vertex, (position, normal, binormal)) in vertices.iter_mut().zip(moved) {
            vertex.position = position;
            vertex.normal = normal;
            if let Some(binormal) = binormal {
                vertex.binormal = binormal;
            }
        }
        let offset = first * size_of::<RenderModelPreviewVertex>();
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vertex_buffer));
            gl.buffer_sub_data_u8_slice(glow::ARRAY_BUFFER, offset as i32, slice_bytes(vertices));
        }
    }

    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn upload_geometry(&mut self, gl: &glow::Context, frame: &ModelGpuFrame) {
        self.mesh_id = Some(frame.mesh_id);
        self.sort_points = sort_points(&frame.preview);
        self.particle_ground = particle_ground(&frame.preview);
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            gl.bind_vertex_array(Some(self.vertex_array));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vertex_buffer));
            gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                slice_bytes(&frame.preview.vertices),
                glow::STATIC_DRAW,
            );
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(self.index_buffer));
            gl.buffer_data_u8_slice(
                glow::ELEMENT_ARRAY_BUFFER,
                slice_bytes(&frame.preview.indices),
                glow::STATIC_DRAW,
            );
            // Each stream the games' models carry, in its own place in the buffer.
            for stream in vertex_streams() {
                stream.upload(gl, &frame.preview, self.prt_buffer);
            }
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vertex_buffer));
        }
        self.grid_built = false;
    }

    /// Upload the maps of the sprites, flares, antennas and effects the
    /// slot's geometry draws, once per geometry.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(in crate::app::model_preview) unsafe fn sync_sprite_textures(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
    ) {
        if self.flare_geometry == Some(frame.geometry_id) {
            return;
        }
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let drained = self
                .particle_textures
                .drain(..)
                .chain(self.strip_textures.drain(..));
            for texture in drained.flatten().flatten() {
                gl.delete_texture(texture);
            }
            let maps = |look: &particles::SpriteShader| sprite_maps(gl, look);
            self.particle_textures = frame
                .preview
                .particles
                .iter()
                .map(|system| maps(&system.look.shader))
                .collect();
            self.strip_textures = frame
                .preview
                .gen3
                .strips
                .iter()
                .map(|strip| maps(strip.shader()))
                .collect();
            if let Some(texture) = self.cheap_texture.take() {
                gl.delete_texture(texture);
            }
            let render = frame
                .preview
                .gen3
                .cheap_emitters
                .first()
                .and_then(|at| at.library().render_texture());
            self.cheap_texture = render.and_then(|render| upload_cheap_render_texture(gl, render));
            for texture in self.flare_textures.drain(..).flatten().flatten() {
                gl.delete_texture(texture);
            }
            // Another geometry's flares are other flares.
            self.flare_occlusion
                .clear(&mut crate::app::model_preview::gl::occlusion::GlQueries::new(gl));
            // A flare on many markers is one flare: uploaded once (its
            // bitmap's image is the one `Arc` each instance holds).
            let (mut textures, mut taken) = crate::app::model_preview::gl::upload::upload_distinct(
                &frame.preview.gen3.flares,
                |at| Arc::as_ptr(&at.bitmap().0) as usize,
                |at| {
                    let (image, texels, mips) = at.bitmap();
                    vec![crate::app::model_preview::gl::texture::upload_image_linear(
                        gl, image, *texels, mips.as_deref(), None,
                    )]
                },
            );
            let (game_textures, game_taken) = super::game::game_flare_images(gl, frame);
            let offset = textures.len();
            textures.extend(game_textures);
            taken.extend(game_taken.into_iter().map(|at| offset + at));
            self.flare_textures = textures;
            self.flare_texture_of = taken;
            for texture in self.antenna_textures.drain(..).flatten() {
                gl.delete_texture(texture);
            }
            self.antenna_textures = frame
                .preview
                .antennas
                .iter()
                .map(|antenna| match &antenna.gen3_bitmap {
                    Some((image, texels, mips)) => {
                        crate::app::model_preview::gl::texture::upload_image_linear(
                            gl,
                            image,
                            *texels,
                            mips.as_deref(),
                            Some(antenna.sampler()),
                        )
                    }
                    None => upload_image(gl, &antenna.image),
                })
                .collect();
            for texture in self.volume_textures.drain(..).flatten() {
                gl.delete_texture(texture);
            }
            self.volume_textures = frame
                .preview
                .gen3
                .light_volumes
                .iter()
                .map(|at| {
                    let (image, texels, mips) = at.bitmap()?;
                    crate::app::model_preview::gl::texture::upload_image_linear(
                        gl,
                        image,
                        *texels,
                        mips.as_deref(),
                        at.sampler(),
                    )
                })
                .collect();
            self.flare_geometry = Some(frame.geometry_id);
        }
    }

    /// The images flare instance `index` draws (the gen3 flares first, then
    /// the game's own), shared with every instance of the same flare.
    pub(in crate::app::model_preview) fn flare_images(
        &self,
        index: usize,
    ) -> Option<&[Option<glow::NativeTexture>]> {
        let at = *self.flare_texture_of.get(index)?;
        self.flare_textures.get(at).map(Vec::as_slice)
    }

    /// How many models the slot has taken.
    pub(in crate::app::model_preview) fn uploads(&self) -> u64 {
        self.uploads
    }

    /// Start every simulation over, for a model new to this slot.
    ///
    /// The fields restart on their own only when their count changes or time
    /// goes back, so a slot taken over by another model would step the last
    /// model's particles, flags and cloth against the new model's definitions.
    pub(super) fn restart_simulations(&mut self) {
        self.simulations = SlotSimulations::default();
    }

    /// Build the ground grid for this slot's model, once.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn sync_grid(&mut self, gl: &glow::Context, frame: &ModelGpuFrame) {
        if self.grid_built {
            return;
        }
        let (vertices, axis_start) = grid_line_vertices(&frame.preview);
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.grid_vertex_buffer));
            gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                slice_bytes(&vertices),
                glow::STATIC_DRAW,
            );
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
        }
        self.grid_axis_start = axis_start as i32;
        self.grid_vertex_count = vertices.len() as i32;
        self.grid_built = true;
    }

    /// Bring the slot's textures in line with the frame's, uploading only
    /// when they changed or arrived.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn sync_textures(&mut self, gl: &glow::Context, frame: &ModelGpuFrame) {
        // Untextured modes keep what is uploaded: switching back must not
        // upload every map again in the paint callback. They draw without it
        // (see `bound_materials`).
        if frame.textures.is_none() {
            return;
        }
        let wanted = Some(frame.textures_id);
        if self.uploaded_textures == wanted {
            return;
        }
        self.uploaded_textures = wanted;
        let Some(textures) = frame.textures.as_ref() else {
            return;
        };
        // One texture per decoded image, however many materials bind it: the
        // resolve hands each the same decode of a map. A slot's wrap is part
        // of its texture; its scale is a uniform. Kept across uploads, so new
        // textures (one material re-resolved by the Material Editor) upload
        // only the images they did not have.
        self.slot_pool.begin();
        self.pass_pool.begin();
        let (slots, passes_shared) = (&mut self.slot_pool, &mut self.pass_pool);
        self.materials = textures
            .iter()
            .map(|material| {
                let mut uploaded = MaterialGlTextures::default();
                for slot in ALL_SLOTS {
                    let index = slot as usize;
                    let Some(image) = material.get(slot) else {
                        continue;
                    };
                    uploaded.uv_scales[index] = image.scale;
                    let key = (Arc::as_ptr(&image.rgba) as usize, image.repeat_x, image.repeat_y);
                    uploaded.textures[index] =
                        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
                        slots.get(key, || Arc::clone(&image.rgba), || unsafe { upload_dx9_image(gl, &Image::Flat(image.clone()), None) });
                }
                uploaded.detail = material.detail;
                let mut upload = |passes: &[Dx9DrawPass]| -> Vec<Vec<Option<glow::NativeTexture>>> {
                    passes
                        .iter()
                        .map(|pass| {
                            pass.textures
                                .iter()
                                .map(|texture| {
                                    let image = texture.bound_image()?;
                                    passes_shared.get(
                                        Arc::as_ptr(image) as usize,
                                        || Arc::clone(image),
                                        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
                                        || unsafe { upload_dx9_image(gl, image, texture.mips.as_deref()) },
                                    )
                                })
                                .collect()
                        })
                        .collect()
                };
                uploaded.dx9_textures =
                    std::array::from_fn(|layer| upload(&material.dx9_layers[layer]));
                uploaded
            })
            .collect();
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            self.slot_pool.finish(gl);
            self.pass_pool.finish(gl);
        }
    }
}

/// GL textures by the decoded image each was made from, kept from one upload
/// to the next: an upload takes what it can from here and makes the rest,
/// and what it no longer binds is deleted.
///
/// Keyed by the image's address, with the image kept alive beside its
/// texture (`A`), so the address can't be taken by another image while the
/// texture stands for it.
pub(in crate::app::model_preview) struct TexturePool<K, A> {
    entries: HashMap<K, (A, glow::NativeTexture)>,
    used: std::collections::HashSet<K>,
}

impl<K, A> Default for TexturePool<K, A> {
    fn default() -> Self {
        Self { entries: HashMap::new(), used: std::collections::HashSet::new() }
    }
}

impl<K: std::hash::Hash + Eq + Clone, A> TexturePool<K, A> {
    /// Start an upload: nothing is used by it yet.
    pub(in crate::app::model_preview) fn begin(&mut self) {
        self.used.clear();
    }

    /// The texture of the image `key`, made by `upload` (with `keep` kept
    /// beside it) the first time it is asked for.
    pub(in crate::app::model_preview) fn get(
        &mut self,
        key: K,
        keep: impl FnOnce() -> A,
        upload: impl FnOnce() -> Option<glow::NativeTexture>,
    ) -> Option<glow::NativeTexture> {
        let texture = match self.entries.get(&key) {
            Some((_, texture)) => *texture,
            None => {
                let texture = upload()?;
                self.entries.insert(key.clone(), (keep(), texture));
                texture
            }
        };
        self.used.insert(key);
        Some(texture)
    }

    /// End an upload: delete what it did not use.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(in crate::app::model_preview) unsafe fn finish(&mut self, gl: &glow::Context) {
        let used = &self.used;
        self.entries.retain(|key, (_, texture)| {
            let keep = used.contains(key);
            if !keep {
                // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
                unsafe { gl.delete_texture(*texture) };
            }
            keep
        });
    }

    /// How many textures it holds.
    #[cfg(all(test, any(target_os = "macos", windows)))]
    pub(in crate::app::model_preview) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// One material's textures on the GPU, in `TextureSlot` order.
pub(in crate::app::model_preview) struct MaterialGlTextures {
    pub(in crate::app::model_preview) textures: [Option<glow::NativeTexture>; SLOT_COUNT],
    /// By `Dx9Layer` and pass, one texture per entry of its `textures`.
    pub(in crate::app::model_preview) dx9_textures:
        [Vec<Vec<Option<glow::NativeTexture>>>; DX9_LAYER_COUNT],
    pub(super) uv_scales: [[f32; 2]; SLOT_COUNT],
    pub(in crate::app::model_preview) detail: DetailComposition,
}

impl Default for MaterialGlTextures {
    fn default() -> Self {
        Self {
            textures: Default::default(),
            dx9_textures: Default::default(),
            uv_scales: [[1.0; 2]; SLOT_COUNT],
            detail: DetailComposition::default(),
        }
    }
}

/// Where particles land: the grid, or under the object if that hangs below
/// it. It depends on the mesh alone, so it is found when the mesh uploads.
pub(in crate::app::model_preview) fn particle_ground(preview: &crate::app::model_preview::data::RenderModelPreview) -> f32 {
    preview.vertices.iter().map(|vertex| vertex.position[2]).fold(0.0, f32::min)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Particles land on the grid, or under the object where it hangs below.
    #[test]
    fn particles_land_on_the_grid_or_under_the_object() {
        let vertex = |z: f32| RenderModelPreviewVertex { position: [0.0, 0.0, z], ..Default::default() };
        let mut preview = crate::app::model_preview::data::RenderModelPreview {
            vertices: vec![vertex(1.0), vertex(3.0)],
            ..Default::default()
        };
        assert_eq!(particle_ground(&preview), 0.0);
        preview.vertices.push(vertex(-2.5));
        assert_eq!(particle_ground(&preview), -2.5);
    }

    /// An image already uploaded is not uploaded again, and an upload that
    /// no longer binds one deletes its texture: the Material Editor's edit
    /// of one material uploads that material's new maps alone.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_texture_pool_uploads_each_image_once_and_keeps_only_what_is_bound() {
        let gl = crate::app::model_preview::harness::headless_gl();
        let mut pool: TexturePool<usize, ()> = TexturePool::default();
        let mut uploads = 0;
        let take = |pool: &mut TexturePool<usize, ()>, image: usize, uploads: &mut usize| {
            pool.get(image, || (), || {
                *uploads += 1;
                // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
                unsafe { gl.create_texture().ok() }
            })
        };
        pool.begin();
        let first = take(&mut pool, 1, &mut uploads);
        assert_eq!(take(&mut pool, 1, &mut uploads), first, "a second binding shares the texture");
        take(&mut pool, 2, &mut uploads);
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe { pool.finish(&gl) };
        assert_eq!((uploads, pool.len()), (2, 2));

        // The next upload binds the first image and a new one.
        pool.begin();
        assert_eq!(take(&mut pool, 1, &mut uploads), first, "kept from the upload before");
        take(&mut pool, 3, &mut uploads);
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe { pool.finish(&gl) };
        assert_eq!(uploads, 3, "only the new image went up");
        assert_eq!(pool.len(), 2, "the image no longer bound went");
    }

    /// Two previews on screen draw alternately. Each model is uploaded once
    /// and then stays; with one slot, every draw replaced the other model.
    #[test]
    fn two_visible_previews_each_upload_once() {
        let mut table = ModelSlotTable::default();
        let previews = [Arc::new(RenderModelPreview::default()), Arc::new(RenderModelPreview::default())];
        let mut uploads = 0;
        let mut slots = std::collections::HashSet::new();
        // UI frames count from 1: frame 0 is the harness's, on screen for none.
        for frame in 1..100 {
            for (geometry, preview) in [10, 20].into_iter().zip(&previews) {
                let (slot, upload) = table.acquire(geometry, frame, preview);
                uploads += usize::from(upload);
                slots.insert((geometry, slot));
            }
        }
        assert_eq!(uploads, 2);
        assert_eq!(slots.len(), 2, "each model keeps its own slot");
    }

    /// However many previews are on screen, each has its own slot: none is
    /// taken from a model drawn this frame or the last, and the slots grow
    /// to the previews shown.
    #[test]
    fn every_preview_on_screen_keeps_its_slot() {
        let mut table = ModelSlotTable::default();
        let previews: Vec<_> = (0..6).map(|_| Arc::new(RenderModelPreview::default())).collect();
        let mut uploads = 0;
        // UI frames count from 1: frame 0 is the harness's, on screen for none.
        for frame in 1..10 {
            for (geometry, preview) in previews.iter().enumerate() {
                uploads += usize::from(table.acquire(geometry as u64, frame, preview).1);
            }
        }
        assert_eq!(uploads, 6, "six previews, six uploads, past the old four");
        assert!((0..6).all(|geometry| table.holds(geometry)));
    }

    /// A model off screen (a hidden tab) gives up its slot to a new one, the
    /// one drawn longest ago first; one still on screen never does.
    #[test]
    fn a_model_off_screen_gives_up_its_slot() {
        let mut table = ModelSlotTable::default();
        let previews: Vec<_> = (0..4).map(|_| Arc::new(RenderModelPreview::default())).collect();
        table.acquire(1, 1, &previews[1]);
        table.acquire(2, 2, &previews[2]);
        // 3 joins while 1 and 2 are on screen, so takes a slot of its own.
        assert_eq!(table.acquire(3, 2, &previews[3]), (2, true));
        assert_eq!(table.acquire(3, 10, &previews[3]), (2, false));
        // At frame 10, 1 and 2 are off screen and 1 was drawn longest ago.
        assert_eq!(table.acquire(4, 10, &previews[0]), (0, true), "model 1's slot");
        assert!(!table.holds(1) && table.holds(2));
        // At frame 11, 3 and 4 were drawn last frame: 2's is the one to take.
        assert_eq!(table.acquire(5, 11, &previews[0]), (1, true));
        assert_eq!(table.acquire(6, 11, &previews[0]), (3, true), "on screen: a new slot");
    }

    /// A closed preview's slot is emptied once it is off screen, and the next
    /// new model takes it before any other.
    #[test]
    fn a_closed_previews_slot_is_emptied_and_reused() {
        let mut table = ModelSlotTable::default();
        let kept = Arc::new(RenderModelPreview::default());
        let closing = Arc::new(RenderModelPreview::default());
        table.acquire(1, 1, &kept);
        table.acquire(2, 1, &closing);
        drop(closing);
        assert!(table.closed(2).is_empty(), "drawn last frame: still on screen");
        assert_eq!(table.closed(3), [1], "closed and off screen");
        assert!(!table.holds(2) && table.holds(1), "a hidden but open preview stays");
        assert_eq!(table.acquire(3, 3, &kept), (1, true), "the emptied slot");
    }

    /// Outside a UI (the harness, frame 0) no model is on screen: a new one
    /// takes a slot rather than adding one, and a closed one's is emptied.
    /// A snapshot's frame 0 leaves a model drawn on screen where it was.
    #[test]
    fn frame_zero_keeps_nothing_on_screen() {
        let mut table = ModelSlotTable::default();
        let first = Arc::new(RenderModelPreview::default());
        let second = Arc::new(RenderModelPreview::default());
        assert_eq!(table.acquire(1, 0, &first), (0, true));
        assert_eq!(table.acquire(2, 0, &second), (0, true), "the harness's next shot takes it");
        drop(second);
        assert_eq!(table.closed(0), [0]);
        table.acquire(1, 7, &first);
        table.acquire(1, 0, &first);
        let other = Arc::new(RenderModelPreview::default());
        assert_eq!(table.acquire(3, 8, &other), (1, true), "drawn at 7: still on screen at 8");
    }
}
