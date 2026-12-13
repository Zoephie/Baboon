//! The Model Preview's snapshot on the wgpu renderer: what
//! `renderer/snapshot.rs` does on GL. Owned by SW-2.
//!
//! The frame on screen is drawn again on black and on white (the caller's
//! [`DrawFrame`] draws it exactly as the viewport does), the egui helpers
//! (markers, armature, bounding sphere) are drawn over each through an
//! `egui_wgpu::Renderer` of the snapshot's own, and the two are matted on
//! the GPU (`snapshot_matte.frag` in WGSL, held to
//! `model_preview::snapshot::matte_pixel` by its test) and read back through
//! `next/gpu/readback.rs`. An image larger than the GPU draws at once is
//! drawn in tiles, each through its window of the camera
//! (`ModelGpuCamera::windowed`); as on GL, tiles leave the composite's zoom
//! and the helpers to the clipboard's worker ([`TiledFinish`]).
//!
//! The renderer's pictures are stored as GL stores them, bottom row first
//! (its vertex stages flip clip y), so the matte flips them back, and the
//! helpers are drawn flipped to land on the picture's rows.
//!
//! Differences from GL, stated: the two renders are the LDR target's
//! `Rgba8Unorm` (GL's are `RGBA16F`), so light added past 1.0 over white
//! clamps, and the matte reads byte inputs.
//!
//! The bloom is built once, from the whole picture at the viewport's size
//! on black, and every draw after adds it through its window (GL's
//! `held_bloom`, `effects::held_bloom`): on white the background would
//! otherwise bloom, and a tile's own bloom would stop at its edges.

use eframe::egui;
use eframe::egui_wgpu;

use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::next::gpu::readback::read_back;
use crate::app::model_preview::next::gpu::targets::LDR_FORMAT;
use crate::app::model_preview::next::gpu::{Gpu, SceneTargets, with_error_scope};
use crate::app::model_preview::next::effects::held_bloom::HeldBloom;
use crate::app::model_preview::next::stages::FrameStats;
use std::sync::Arc;
use crate::app::model_preview::snapshot::{SnapshotImage, SnapshotRequest, TiledFinish, snapshot_refusal};

/// The largest tile a snapshot draws, as GL's `TILE_LIMIT`.
pub const TILE_LIMIT: i32 = 4096;

/// The largest side a snapshot draws at once on `gpu`: its 2D texture
/// limit, or [`TILE_LIMIT`]. A larger snapshot is drawn in tiles.
pub fn snapshot_size_limit(gpu: &Gpu) -> i32 {
    i32::try_from(gpu.limits.max_texture_dimension_2d).unwrap_or(i32::MAX).min(TILE_LIMIT)
}

/// The egui font atlas, which the helpers' text samples: take it when the
/// request is made.
pub fn font_atlas(ctx: &egui::Context) -> egui::ColorImage {
    ctx.fonts(|fonts| fonts.image())
}

/// One draw a snapshot asks of the caller.
pub(in crate::app::model_preview) struct SnapshotDraw<'a> {
    /// The frame to draw: on black or white (`background`), without the grid
    /// or the Material Editor's hover, its camera windowed to the tile.
    pub(in crate::app::model_preview) frame: &'a ModelGpuFrame,
    /// Where: the LDR target must hold the picture after the draw.
    pub(in crate::app::model_preview) targets: &'a SceneTargets,
    /// Drawn in tiles: leave the composite's `view_scale` out (a tile can't
    /// sample its neighbours) and report it.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub(in crate::app::model_preview) tiled: bool,
}

/// What the caller's draw did.
pub(in crate::app::model_preview) struct SnapshotDrawn {
    pub(in crate::app::model_preview) stats: FrameStats,
    /// The zoom a tiled draw left out (GL's `tile_view_scale`); 1.0 when
    /// none was, or the draw was not tiled.
    pub(in crate::app::model_preview) view_scale_left: f32,
}

/// The caller's drawing of a frame, recorded on the encoder given.
pub(in crate::app::model_preview) type DrawFrame<'a> =
    dyn FnMut(&Gpu, &SnapshotDraw<'_>, &mut wgpu::CommandEncoder) -> Result<SnapshotDrawn, String> + 'a;

/// Draw `request` and leave its result and notes in it, as GL's
/// `renderer::paint_snapshot`: the first paint to claim it draws, every
/// later one returns. It submits and waits on its own work, so it can run
/// on the UI thread or in a paint callback's `prepare`.
pub(in crate::app::model_preview) fn paint_snapshot(gpu: &Gpu, request: &SnapshotRequest, font: Option<&egui::ColorImage>, draw: &mut DrawFrame<'_>) {
    if !request.claim_paint() {
        return;
    }
    let mut notes = Vec::new();
    let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| draw_snapshot(gpu, request, font, draw, snapshot_size_limit(gpu), &mut notes)));
    request.set_notes(notes);
    let result = drawn.unwrap_or_else(|panic| Err(format!("drawing the snapshot crashed: {}", crate::app::shell::worker::panic_detail(panic.as_ref()))));
    request.set_result(result);
}

/// The snapshot, in tiles no larger than `limit` a side; what the draws
/// raised goes in `notes`.
pub(in crate::app::model_preview) fn draw_snapshot(
    gpu: &Gpu,
    request: &SnapshotRequest,
    font: Option<&egui::ColorImage>,
    draw: &mut DrawFrame<'_>,
    limit: i32,
    notes: &mut Vec<String>,
) -> Result<SnapshotImage, String> {
    let [width, height] = request.size;
    if width < 1 || height < 1 {
        return Err("the viewport has no size to snapshot".to_owned());
    }
    if let Some(refusal) = snapshot_refusal(request.size) {
        return Err(refusal);
    }
    let margin = ((32.0 * request.scale).ceil() as i32).min(limit / 8);
    let tiles = snapshot_tiles(request.size, limit, margin)?;
    let bytes = width as usize * height as usize * 4;
    let mut rgba = Vec::new();
    if rgba.try_reserve_exact(bytes).is_err() {
        return Err(format!("there is not the memory for a {width} × {height} snapshot"));
    }
    rgba.resize(bytes, 0u8);
    let held = HeldBloom::new();
    // The bloom, from the whole picture at the viewport's size on black:
    // the viewport's own, which every draw after adds (GL's `held_bloom`).
    if request.frame.game_shaders {
        let on_screen = request.size.map(|side| ((side as f32 / request.scale).round() as i32).clamp(1, limit) as u32);
        let mut frame = (*request.frame).clone();
        frame.show_grid = false;
        frame.highlight.clear();
        frame.background = [0.0; 3];
        let made = with_error_scope(gpu, || -> Result<(), String> {
            let targets = SceneTargets::new(gpu, on_screen);
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("snapshot bloom") });
            held.capture(|| draw(gpu, &SnapshotDraw { frame: &frame, targets: &targets, tiled: false }, &mut encoder))?;
            gpu.queue.submit([encoder.finish()]);
            Ok(())
        });
        match made {
            Ok(result) => result?,
            Err(error) => return Err(format!("the snapshot's bloom failed: {error}")),
        }
    }
    let mut snapshot = Snapshot { gpu, request, font, helpers: None, matte: None, notes, held };
    // One tile draws everything, its composite zooming the model under the
    // helpers. Tiles draw the model alone, and the helpers in a pass of
    // their own, both finished on the clipboard's worker.
    let tiled = tiles.len() > 1;
    let layers = if tiled { Layers::Model } else { Layers::Both };
    let view_scale = snapshot.draw_tiles(draw, &tiles, layers, tiled, &mut rgba)?;
    let mut finish = None;
    if tiled {
        let helpers = if has_meshes(&request.helpers) {
            let mut helpers = Vec::new();
            if helpers.try_reserve_exact(bytes).is_err() {
                return Err(format!("there is not the memory for a {width} × {height} snapshot's helpers"));
            }
            helpers.resize(bytes, 0u8);
            snapshot.draw_tiles(draw, &tiles, Layers::Helpers, tiled, &mut helpers)?;
            Some(helpers)
        } else {
            None
        };
        finish = Some(TiledFinish { view_scale, helpers });
    }
    Ok(SnapshotImage { width: width as usize, height: height as usize, rgba, finish })
}

/// What a tile draws: the frame, the helpers over it, or both.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Layers {
    Both,
    Model,
    Helpers,
}

impl Layers {
    fn model(self) -> bool {
        self != Self::Helpers
    }

    fn helpers(self) -> bool {
        self != Self::Model
    }
}

/// Whether `helpers` has anything to draw.
fn has_meshes(helpers: &[egui::ClippedPrimitive]) -> bool {
    helpers.iter().any(|primitive| match &primitive.primitive {
        egui::epaint::Primitive::Mesh(mesh) => !mesh.indices.is_empty(),
        _ => false,
    })
}

/// One tile of a snapshot, in pixels of the whole image from its
/// bottom-left corner (as GL counts): what is drawn, margin and all, and the
/// inside of it that goes into the image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::model_preview) struct SnapshotTile {
    /// `[x, y, width, height]`.
    pub(in crate::app::model_preview) drawn: [i32; 4],
    pub(in crate::app::model_preview) kept: [i32; 4],
}

/// The tiles that cover an image of `size`, none wider or taller than
/// `limit`: GL's `snapshot_tiles` (one, the whole image, when it fits; else
/// a grid whose insides meet edge to edge, each drawn with `margin` more on
/// every side within the image).
pub(in crate::app::model_preview) fn snapshot_tiles(size: [i32; 2], limit: i32, margin: i32) -> Result<Vec<SnapshotTile>, String> {
    let [width, height] = size;
    if let Some(refusal) = snapshot_refusal(size) {
        return Err(refusal);
    }
    if width <= limit && height <= limit {
        let whole = [0, 0, width, height];
        return Ok(vec![SnapshotTile { drawn: whole, kept: whole }]);
    }
    let inside = limit - 2 * margin;
    if inside < 64 {
        return Err(format!("{width} × {height} is too large to draw in tiles of {limit} pixels"));
    }
    let mut tiles = Vec::new();
    let mut y = 0;
    while y < height {
        let kept_height = inside.min(height - y);
        let mut x = 0;
        while x < width {
            let kept_width = inside.min(width - x);
            let (left, bottom) = ((x - margin).max(0), (y - margin).max(0));
            let (right, top) = ((x + kept_width + margin).min(width), (y + kept_height + margin).min(height));
            tiles.push(SnapshotTile { drawn: [left, bottom, right - left, top - bottom], kept: [x, y, kept_width, kept_height] });
            x += kept_width;
        }
        y += kept_height;
    }
    Ok(tiles)
}

/// `tile`'s kept inside, from `image` (the tile drawn, top row first), into
/// `rgba`, the whole image's, top row first: GL's `place_tile`.
fn place_tile(rgba: &mut [u8], size: [i32; 2], tile: &SnapshotTile, image: &SnapshotImage) {
    let (width, height) = (size[0] as usize, size[1] as usize);
    let [drawn_x, drawn_y, _, drawn_h] = tile.drawn.map(|edge| edge as usize);
    let [kept_x, kept_y, kept_w, kept_h] = tile.kept.map(|edge| edge as usize);
    let drawn_top = drawn_y + drawn_h;
    for row in 0..kept_h {
        let from_bottom = kept_y + kept_h - 1 - row;
        let whole_row = height - 1 - from_bottom;
        let tile_row = drawn_top - 1 - from_bottom;
        let from = (tile_row * image.width + (kept_x - drawn_x)) * 4;
        let to = (whole_row * width + kept_x) * 4;
        rgba[to..to + kept_w * 4].copy_from_slice(&image.rgba[from..from + kept_w * 4]);
    }
}

/// `helpers` (in points from the viewport's top-left corner, `height` points
/// tall) flipped to count from its bottom, as the renderer's pictures are
/// stored, and moved so `origin` (points from the bottom-left) is the
/// target's corner. Paint callbacks are left out: helpers hold none.
fn flipped_primitives(helpers: &[egui::ClippedPrimitive], height: f32, origin: [f32; 2]) -> Vec<egui::ClippedPrimitive> {
    helpers
        .iter()
        .filter_map(|clipped| {
            let egui::epaint::Primitive::Mesh(mesh) = &clipped.primitive else { return None };
            let mut mesh = mesh.clone();
            for vertex in &mut mesh.vertices {
                vertex.pos = egui::pos2(vertex.pos.x - origin[0], height - vertex.pos.y - origin[1]);
            }
            let clip = clipped.clip_rect;
            let clip_rect = egui::Rect::from_min_max(
                egui::pos2(clip.min.x - origin[0], height - clip.max.y - origin[1]),
                egui::pos2(clip.max.x - origin[0], height - clip.min.y - origin[1]),
            );
            Some(egui::ClippedPrimitive { clip_rect, primitive: egui::epaint::Primitive::Mesh(mesh) })
        })
        .collect()
}

/// The matte, `snapshot_matte.frag`: the frame on black and on white, each
/// pixel `C + T · background`, into straight colour and alpha; rows flipped
/// to top first.
pub const MATTE_WGSL: &str = r#"
@group(0) @binding(0) var black: texture_2d<f32>;
@group(0) @binding(1) var white: texture_2d<f32>;

@vertex
fn vs_matte(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(i & 2u) * 2.0 - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs_matte(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(black));
    var at = vec2<i32>(frag.xy);
    at.y = size.y - 1 - at.y;
    let c = max(textureLoad(black, at, 0).rgb, vec3<f32>(0.0));
    let t = clamp(textureLoad(white, at, 0).rgb - c, vec3<f32>(0.0), vec3<f32>(1.0));
    let cover = 1.0 - (t.r + t.g + t.b) / 3.0;
    let alpha = clamp(max(cover, max(c.r, max(c.g, c.b))), 0.0, 1.0);
    if (alpha < 0.5 / 255.0) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(clamp(c / alpha, vec3<f32>(0.0), vec3<f32>(1.0)), alpha);
}
"#;

/// A picture-sized `Rgba8Unorm` texture a snapshot draws into and reads.
fn picture_texture(gpu: &Gpu, size: [u32; 2], label: &str) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: LDR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// A pass onto `view` that loads it (`clear: None`) or clears it to grey
/// `clear` with alpha 0, as GL's `draw_on` clears.
fn picture_pass<'e>(encoder: &'e mut wgpu::CommandEncoder, view: &wgpu::TextureView, label: &str, clear: Option<f64>) -> wgpu::RenderPass<'e> {
    let load = match clear {
        Some(value) => wgpu::LoadOp::Clear(wgpu::Color { r: value, g: value, b: value, a: 0.0 }),
        None => wgpu::LoadOp::Load,
    };
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// The matte's pipeline.
struct Matte {
    pipeline: wgpu::RenderPipeline,
}

impl Matte {
    fn new(gpu: &Gpu) -> Self {
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("snapshot matte"), source: wgpu::ShaderSource::Wgsl(MATTE_WGSL.into()) });
        let pipeline = gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("snapshot matte"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_matte"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_matte"),
                targets: &[Some(wgpu::ColorTargetState { format: LDR_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline }
    }

    /// `black` and `white` (`size`, bottom row first) matted, read back top
    /// row first.
    fn run(&self, gpu: &Gpu, black: &wgpu::Texture, white: &wgpu::Texture, size: [u32; 2]) -> SnapshotImage {
        let layout = self.pipeline.get_bind_group_layout(0);
        let black_view = black.create_view(&wgpu::TextureViewDescriptor::default());
        let white_view = white.create_view(&wgpu::TextureViewDescriptor::default());
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("snapshot matte"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&black_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&white_view) },
            ],
        });
        let out = picture_texture(gpu, size, "snapshot matte");
        let out_view = out.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("snapshot matte") });
        {
            let mut pass = picture_pass(&mut encoder, &out_view, "snapshot matte", Some(0.0));
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        gpu.queue.submit([encoder.finish()]);
        let rgba = read_back(gpu, &out, wgpu::TextureAspect::All, 0, 0);
        SnapshotImage { width: size[0] as usize, height: size[1] as usize, rgba, finish: None }
    }
}

/// The egui painter the helpers draw through: gamma, premultiplied, over
/// what is there, as GL's `snapshot_helpers` draw; no dithering, which GL's
/// helpers never had.
fn helpers_renderer(gpu: &Gpu, font: Option<&egui::ColorImage>) -> egui_wgpu::Renderer {
    let options = egui_wgpu::RendererOptions { dithering: false, ..Default::default() };
    let mut renderer = egui_wgpu::Renderer::new(&gpu.device, LDR_FORMAT, options);
    if let Some(font) = font {
        let delta = egui::epaint::ImageDelta::full(font.clone(), egui::TextureOptions::LINEAR);
        renderer.update_texture(&gpu.device, &gpu.queue, egui::TextureId::default(), &delta);
    }
    renderer
}

/// One snapshot's drawing.
struct Snapshot<'a> {
    gpu: &'a Gpu,
    request: &'a SnapshotRequest,
    font: Option<&'a egui::ColorImage>,
    helpers: Option<egui_wgpu::Renderer>,
    matte: Option<Matte>,
    notes: &'a mut Vec<String>,
    /// The bloom built once from the whole picture, which every tile's
    /// draws add (`effects::held_bloom`).
    held: Arc<HeldBloom>,
}

impl Snapshot<'_> {
    /// `layers` of every tile, each matted and put in its place in `rgba`;
    /// the zoom the draws left out.
    fn draw_tiles(&mut self, draw: &mut DrawFrame<'_>, tiles: &[SnapshotTile], layers: Layers, tiled: bool, rgba: &mut [u8]) -> Result<f32, String> {
        let mut view_scale = 1.0;
        for tile in tiles {
            let (image, left) = self.draw_tile(draw, tile, layers, tiled)?;
            if layers.model() {
                view_scale = left;
            }
            place_tile(rgba, self.request.size, tile, &image);
        }
        Ok(view_scale)
    }

    /// One tile, drawn through its window of the picture on black and
    /// white, the helpers over each, and matted.
    fn draw_tile(&mut self, draw: &mut DrawFrame<'_>, tile: &SnapshotTile, layers: Layers, tiled: bool) -> Result<(SnapshotImage, f32), String> {
        let gpu = self.gpu;
        let [width, height] = self.request.size.map(|side| side as f32);
        let [x, y, w, h] = tile.drawn;
        let window = [
            2.0 * x as f32 / width - 1.0,
            2.0 * y as f32 / height - 1.0,
            2.0 * (x + w) as f32 / width - 1.0,
            2.0 * (y + h) as f32 / height - 1.0,
        ];
        let mut frame = (*self.request.frame).clone();
        frame.camera = frame.camera.windowed(window);
        frame.show_grid = false;
        frame.highlight.clear();
        let size = [w as u32, h as u32];
        let made = with_error_scope(gpu, || -> Result<(SnapshotImage, f32), String> {
            let targets = layers.model().then(|| SceneTargets::new(gpu, size));
            let black = picture_texture(gpu, size, "snapshot black");
            let white = picture_texture(gpu, size, "snapshot white");
            let mut view_scale = 1.0;
            for (texture, background) in [(&black, 0.0f32), (&white, 1.0)] {
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("snapshot") });
                match &targets {
                    Some(targets) => {
                        frame.background = [background; 3];
                        // Through its window of the whole picture, from the bottom left.
                        let bloom_window = [x as f32 / width, y as f32 / height, w as f32 / width, h as f32 / height];
                        let drawn = self.held.hold(bloom_window, || draw(gpu, &SnapshotDraw { frame: &frame, targets, tiled }, &mut encoder))?;
                        for error in drawn.stats.errors {
                            if !self.notes.contains(&error) {
                                self.notes.push(error);
                            }
                        }
                        view_scale = drawn.view_scale_left;
                        encoder.copy_texture_to_texture(
                            targets.ldr.texture.as_image_copy(),
                            texture.as_image_copy(),
                            wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                        );
                    }
                    None => drop(picture_pass(&mut encoder, &view, "snapshot clear", Some(f64::from(background)))),
                }
                if layers.helpers() {
                    self.draw_helpers(&mut encoder, &view, tile);
                }
                gpu.queue.submit([encoder.finish()]);
            }
            let matte = self.matte.get_or_insert_with(|| Matte::new(gpu));
            Ok((matte.run(gpu, &black, &white, size), view_scale))
        });
        match made {
            Ok(result) => result,
            Err(error) => Err(format!("the snapshot's GPU work failed: {error}")),
        }
    }

    /// The request's helpers over `view`, through `tile`'s window.
    fn draw_helpers(&mut self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, tile: &SnapshotTile) {
        if !has_meshes(&self.request.helpers) {
            return;
        }
        let (gpu, font, request) = (self.gpu, self.font, self.request);
        let renderer = self.helpers.get_or_insert_with(|| helpers_renderer(gpu, font));
        let [x, y, w, h] = tile.drawn;
        let points = request.points;
        // Pixels per point: the image's over the viewport's, as GL's helper
        // vertex stage maps the viewport's points onto the whole image.
        let pixels_per_point = request.size[0] as f32 / points[0].max(f32::MIN_POSITIVE);
        let primitives = flipped_primitives(&request.helpers, points[1], [x as f32 / pixels_per_point, y as f32 / pixels_per_point]);
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: [w as u32, h as u32], pixels_per_point };
        // Its own command buffers are its paint callbacks', which helpers
        // never hold; any go first all the same.
        let callbacks = renderer.update_buffers(&gpu.device, &gpu.queue, encoder, &primitives, &screen);
        if !callbacks.is_empty() {
            gpu.queue.submit(callbacks);
        }
        let mut pass = picture_pass(encoder, view, "snapshot helpers", None).forget_lifetime();
        renderer.render(&mut pass, &primitives, &screen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image that fits is one tile, the whole of it; one that doesn't is
    /// tiled: the kept insides cover every pixel once, each drawn tile holds
    /// its inside and stays within the limit.
    #[test]
    fn tiles_cover_the_image_once_within_the_limit() {
        assert_eq!(snapshot_tiles([1000, 700], 1024, 64).unwrap(), [SnapshotTile { drawn: [0, 0, 1000, 700], kept: [0, 0, 1000, 700] }]);
        let (size, limit, margin) = ([1500, 1000], 512, 32);
        let tiles = snapshot_tiles(size, limit, margin).unwrap();
        assert!(tiles.len() > 1);
        let mut covered = vec![0u8; (size[0] * size[1]) as usize];
        for tile in &tiles {
            let [dx, dy, dw, dh] = tile.drawn;
            let [kx, ky, kw, kh] = tile.kept;
            assert!(dw <= limit && dh <= limit);
            assert!(dx <= kx && dy <= ky && kx + kw <= dx + dw && ky + kh <= dy + dh);
            for y in ky..ky + kh {
                for x in kx..kx + kw {
                    covered[(y * size[0] + x) as usize] += 1;
                }
            }
        }
        assert!(covered.iter().all(|&count| count == 1));
        assert!(snapshot_tiles([5000, 5000], 100, 32).is_err(), "insides under 64 pixels");
    }

    /// Flipped helpers count from the bottom and move with the tile: a point
    /// 1 from the top of a 10-point viewport lands 9 up, less the origin.
    #[test]
    fn helpers_flip_to_the_stored_rows() {
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(egui::pos2(2.0, 1.0), egui::Color32::RED);
        let helpers = [egui::ClippedPrimitive {
            clip_rect: egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(10.0, 4.0)),
            primitive: egui::epaint::Primitive::Mesh(mesh),
        }];
        let flipped = flipped_primitives(&helpers, 10.0, [1.0, 2.0]);
        let egui::epaint::Primitive::Mesh(mesh) = &flipped[0].primitive else { panic!("a mesh") };
        assert_eq!(mesh.vertices[0].pos, egui::pos2(1.0, 7.0));
        assert_eq!(flipped[0].clip_rect, egui::Rect::from_min_max(egui::pos2(-1.0, 4.0), egui::pos2(9.0, 8.0)));
    }

    fn texture_with(gpu: &Gpu, size: [u32; 2], rgba: &[u8]) -> wgpu::Texture {
        let texture = picture_texture(gpu, size, "test picture");
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size[0] * 4), rows_per_image: None },
            wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        );
        texture
    }

    /// The GPU matte is `matte_pixel` at every pixel of a 16 × 16 pair of
    /// pictures (black ≤ white, every kind of pixel), within a byte, with
    /// its rows flipped to top first. Control: read unflipped, the same
    /// expectation fails.
    #[test]
    fn the_gpu_matte_is_matte_pixel() {
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("the_gpu_matte_is_matte_pixel") else { return };
        let size = [16u32, 16];
        let mut black = Vec::new();
        let mut white = Vec::new();
        for p in 0..256u32 {
            let c = [(p * 37) % 256, (p * 11) % 200, (p * 5) % 97];
            let t = [(p * 91) % 256, (p * 53) % 256, (p * 29) % 256];
            for channel in 0..3 {
                black.push(c[channel] as u8);
                white.push((c[channel] + t[channel]).min(255) as u8);
            }
            black.push(255);
            white.push(255);
        }
        // The background alone, and an opaque surface.
        black[..4].copy_from_slice(&[0, 0, 0, 255]);
        white[..4].copy_from_slice(&[255, 255, 255, 255]);
        black[4..8].copy_from_slice(&[10, 20, 30, 255]);
        white[4..8].copy_from_slice(&[10, 20, 30, 255]);
        let image = Matte::new(gpu).run(gpu, &texture_with(gpu, size, &black), &texture_with(gpu, size, &white), size);
        let expected = |x: usize, y: usize| {
            let at = (y * 16 + x) * 4;
            let unit = |bytes: &[u8]| -> [f32; 3] { std::array::from_fn(|c| f32::from(bytes[at + c]) / 255.0) };
            crate::app::model_preview::snapshot::matte_pixel(unit(&black), unit(&white)).map(|v| (v * 255.0).round() as u8)
        };
        let within = |a: &[u8], b: [u8; 4]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1);
        let (mut flipped_misses, mut unflipped_misses) = (0, 0);
        for y in 0..16 {
            for x in 0..16 {
                let got = &image.rgba[(y * 16 + x) * 4..(y * 16 + x) * 4 + 4];
                if !within(got, expected(x, 15 - y)) {
                    flipped_misses += 1;
                    eprintln!("NOTE matte miss at {x},{y}: {got:?} against {:?}", expected(x, 15 - y));
                }
                if !within(got, expected(x, y)) {
                    unflipped_misses += 1;
                }
            }
        }
        eprintln!("NOTE matte: {flipped_misses} misses flipped, {unflipped_misses} unflipped (the control)");
        assert_eq!(flipped_misses, 0);
        assert!(unflipped_misses > 0, "the control must fail");
        let bottom_left = &image.rgba[(15 * 16) * 4..(15 * 16) * 4 + 4];
        assert_eq!(bottom_left, [0, 0, 0, 0], "the background alone is clear (stored row 0 is the bottom)");
    }

    /// A request for a frame of the empty test model, `size` pixels over a
    /// viewport of the same points, with `helpers`.
    fn request(size: [i32; 2], helpers: Vec<egui::ClippedPrimitive>) -> std::sync::Arc<SnapshotRequest> {
        let state = crate::app::model_preview::state::ModelPreviewState::loaded_empty_for_test("x.vehicle");
        let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0] as f32, size[1] as f32));
        let frame = crate::app::model_preview::frame::build_frame(data, &state, rect, 0.0, [0.0; 3], &[]);
        SnapshotRequest::new(frame, size, helpers, [size[0] as f32, size[1] as f32], 1.0)
    }

    /// A draw that clears the picture to `colour`, or to the frame's
    /// background when `None`.
    fn clearing(colour: Option<[f64; 3]>, calls: &std::cell::Cell<u32>) -> impl FnMut(&Gpu, &SnapshotDraw<'_>, &mut wgpu::CommandEncoder) -> Result<SnapshotDrawn, String> + '_ {
        move |_gpu, draw, encoder| {
            calls.set(calls.get() + 1);
            let [r, g, b] = colour.unwrap_or(draw.frame.background.map(f64::from));
            drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("test draw"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &draw.targets.ldr.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 }), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            }));
            Ok(SnapshotDrawn { stats: FrameStats::default(), view_scale_left: 1.0 })
        }
    }

    /// Drawn whole and in tiles, a frame that covers everything in red
    /// mattes opaque red at every pixel, and one that draws only the
    /// background mattes clear (the control); each tile draws on black and
    /// white.
    #[test]
    fn snapshots_matte_what_the_frame_draws() {
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("snapshots_matte_what_the_frame_draws") else { return };
        for limit in [4096, 96] {
            let request = request([150, 100], Vec::new());
            let calls = std::cell::Cell::new(0);
            let mut notes = Vec::new();
            let mut red = clearing(Some([1.0, 0.0, 0.0]), &calls);
            let image = draw_snapshot(gpu, &request, None, &mut red, limit, &mut notes).expect("drawn");
            let tiles = snapshot_tiles([150, 100], limit, 32.min(limit / 8)).unwrap().len() as u32;
            eprintln!("NOTE limit {limit}: {tiles} tiles, {} draws", calls.get());
            assert_eq!(calls.get(), 2 * tiles, "black and white per tile");
            assert!(image.rgba.as_chunks::<4>().0.iter().all(|pixel| *pixel == [255, 0, 0, 255]), "opaque red everywhere");
            let mut background = clearing(None, &calls);
            let clear = draw_snapshot(gpu, &request, None, &mut background, limit, &mut notes).expect("drawn");
            assert!(clear.rgba.iter().all(|&byte| byte == 0), "the background alone mattes clear");
            assert!(notes.is_empty(), "{notes:?}");
        }
    }

    /// The helpers land where they are on screen: a red band over the top
    /// half of the viewport mattes opaque red there and clear below, drawn
    /// whole and in tiles (where they come back for the worker to lay over).
    #[test]
    fn snapshot_helpers_land_where_they_are_on_screen() {
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("snapshot_helpers_land_where_they_are_on_screen") else { return };
        let mut mesh = egui::Mesh::default();
        mesh.add_colored_rect(egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(150.0, 50.0)), egui::Color32::RED);
        let helpers = vec![egui::ClippedPrimitive { clip_rect: egui::Rect::EVERYTHING, primitive: egui::epaint::Primitive::Mesh(mesh) }];
        let font = egui::ColorImage::filled([1, 1], egui::Color32::WHITE);
        for limit in [4096, 96] {
            let request = request([150, 100], helpers.clone());
            let calls = std::cell::Cell::new(0);
            let mut notes = Vec::new();
            let mut background = clearing(None, &calls);
            let image = draw_snapshot(gpu, &request, Some(&font), &mut background, limit, &mut notes).expect("drawn").finished();
            let at = |x: usize, y: usize| &image.rgba[(y * 150 + x) * 4..(y * 150 + x) * 4 + 4];
            eprintln!("NOTE limit {limit}: top {:?}, bottom {:?}", at(75, 10), at(75, 90));
            assert_eq!(at(75, 10), [255, 0, 0, 255], "the band, at the top");
            assert_eq!(at(75, 90), [0, 0, 0, 0], "clear below it");
        }
    }

    /// The first paint draws the request and leaves its result; a later one
    /// draws nothing.
    #[test]
    fn a_snapshot_is_painted_once() {
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("a_snapshot_is_painted_once") else { return };
        let request = request([8, 8], Vec::new());
        let calls = std::cell::Cell::new(0);
        let mut red = clearing(Some([1.0, 0.0, 0.0]), &calls);
        paint_snapshot(gpu, &request, None, &mut red);
        paint_snapshot(gpu, &request, None, &mut red);
        assert_eq!(calls.get(), 2, "one paint: black and white");
        let image = request.take_result().expect("a result").expect("drawn");
        assert_eq!((image.width, image.height), (8, 8));
        assert!(request.take_notes().is_empty());
    }
}
