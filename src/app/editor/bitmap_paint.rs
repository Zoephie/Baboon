//! The image on a bitmap page's canvas, drawn by a paint callback of its own:
//! the texture holds the image as it is stored, and which channels show is a
//! uniform, so a channel button uploads nothing.

use std::sync::Weak;

use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::epaint::PaintCallbackInfo;
use eframe::epaint::mutex::Mutex;

use super::bitmap_state::{BitmapPreviewBg, BitmapPreviewViewSettings, PageImage, PageImageHandle};
use super::*;
use crate::app::model_preview::next::host::state::host;

/// Which channels the canvas shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct ChannelMask {
    pub(in crate::app) red: bool,
    pub(in crate::app) green: bool,
    pub(in crate::app) blue: bool,
    pub(in crate::app) alpha: bool,
}

/// A [`ChannelMask`] as the shader applies it: `rgb = keep.rgb * stored.rgb +
/// spread * stored.a` and `a = keep.a * stored.a + solid`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ChannelWeights {
    keep: [f32; 4],
    spread: f32,
    solid: f32,
}

impl ChannelMask {
    /// A hidden color is 0 and hidden alpha is opaque. Alpha alone is shown as
    /// an opaque grey picture of itself.
    fn weights(self) -> ChannelWeights {
        let on = |shown: bool| if shown { 1.0 } else { 0.0 };
        if self.alpha && !self.red && !self.green && !self.blue {
            return ChannelWeights { keep: [0.0; 4], spread: 1.0, solid: 1.0 };
        }
        ChannelWeights {
            keep: [on(self.red), on(self.green), on(self.blue), on(self.alpha)],
            spread: 0.0,
            solid: on(!self.alpha),
        }
    }
}

/// Draws a [`PageImage`] over `rect` where `clip`, the canvas, shows it: on
/// `view`'s background and checkerboard, with its border around it, and of its
/// channels those of `channels`. The checkerboard is laid on the screen, so
/// its tiles never zoom with the image. Without a graphics device all but the
/// image itself is drawn.
pub(in crate::app) fn paint_page_image(
    ui: &Ui,
    rect: egui::Rect,
    image: &PageImageHandle,
    view: BitmapPreviewViewSettings,
    channels: ChannelMask,
    clip: egui::Rect,
) {
    let painter = ui.painter();
    painter.rect_filled(clip, 0.0, view.bg.color());
    painter.rect_stroke(clip, 0.0, Stroke::new(1.0_f32, grid_line()), egui::StrokeKind::Middle);

    let shown = rect.intersect(clip);
    let clipped = painter.with_clip_rect(clip);
    if shown.is_positive() {
        if view.show_checkerboard {
            paint_alpha_checker_tiles(painter, shown, egui::Pos2::ZERO);
        }
        if let Some(host) = host(ui.ctx()) {
            let paint = PageImagePaint {
                image: image.clone(),
                rect,
                channels,
                target: host.target_format(),
                bound: Mutex::new(None),
            };
            // Over the whole canvas, not over `shown`: egui skips a callback
            // whose rectangle rounds to no pixels, and an image one texel high
            // can be thinner than one.
            clipped.add(egui_wgpu::Callback::new_paint_callback(clip, paint));
        }
    }
    if view.show_border {
        let color = if view.bg == BitmapPreviewBg::White {
            // fixed: an image border, against the backdrop the user picked
            Color32::from_black_alpha(153)
        } else {
            // fixed: an image border, against the backdrop the user picked
            Color32::from_white_alpha(153)
        };
        clipped.rect_stroke(rect.expand(1.0), 0.0, Stroke::new(2.0_f32, color), egui::StrokeKind::Middle);
    }
}

/// One canvas's image in one frame.
struct PageImagePaint {
    image: PageImageHandle,
    /// The whole image in points, past the canvas's edges when zoomed in.
    rect: egui::Rect,
    channels: ChannelMask,
    /// The format egui's own pass draws into.
    target: wgpu::TextureFormat,
    /// Made by `prepare` for `paint`. Of this canvas alone: two canvases may
    /// show one image in different places and channels.
    bound: Mutex<Option<wgpu::BindGroup>>,
}

impl CallbackTrait for PageImagePaint {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if resources.get::<PageImages>().is_none_or(|images| images.target != self.target) {
            resources.insert(PageImages::new(device, self.target));
        }
        if let Some(images) = resources.get_mut::<PageImages>() {
            *self.bound.lock() = images.bind(device, queue, self, screen);
        }
        Vec::new()
    }

    fn paint(&self, info: PaintCallbackInfo, render_pass: &mut wgpu::RenderPass<'static>, resources: &CallbackResources) {
        let bound = self.bound.lock();
        let (Some(images), Some(group)) = (resources.get::<PageImages>(), &*bound) else {
            return;
        };
        // The corners are placed on the whole window, as egui places its own
        // meshes; the scissor rectangle is already the canvas.
        let [width, height] = info.screen_size_px;
        render_pass.set_viewport(0.0, 0.0, width as f32, height as f32, 0.0, 1.0);
        render_pass.set_pipeline(&images.pipeline);
        render_pass.set_bind_group(0, group, &[]);
        render_pass.draw(0..4, 0..1);
    }
}

/// The pipeline and the textures of the images on show, in egui's callback
/// resources. A new device has new resources, so the textures are made there
/// again from what the pages hold.
struct PageImages {
    target: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    textures: Vec<PageTexture>,
}

struct PageTexture {
    number: u64,
    /// The page's image: gone with its last handle.
    image: Weak<(u64, PageImage)>,
    /// `None`: the device cannot hold this image.
    texture: Option<Uploaded>,
}

#[derive(Clone)]
struct Uploaded {
    view: wgpu::TextureView,
    /// In texels. The texture itself is larger where the image does not end on
    /// a whole block.
    size: [u32; 2],
}

impl PageImages {
    fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitmap page image"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bitmap page image"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(UNIFORM_BYTES as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bitmap page image"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitmap page image"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
            // egui's pass has neither depth nor samples (`shell/startup.rs`).
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target,
                    // egui's own blend: premultiplied color, and the target's
                    // alpha kept filled.
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { target, layout, pipeline, textures: Vec::new() }
    }

    /// What `paint` draws with, or `None` for an image this device cannot hold.
    fn bind(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        paint: &PageImagePaint,
        screen: &ScreenDescriptor,
    ) -> Option<wgpu::BindGroup> {
        let texture = self.texture(device, queue, &paint.image)?;
        // Written through the queue, not `create_buffer_init`, which panics on
        // a lost device.
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bitmap page image"),
            size: UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let corners = clip_corners(paint.rect, screen);
        queue.write_buffer(&uniform, 0, &uniform_bytes(corners, texture.size, paint.channels, self.target.is_srgb()));
        Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bitmap page image"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&texture.view) },
            ],
        }))
    }

    /// `image`'s texture, uploaded at its first draw. Textures of images no
    /// page holds any more go first.
    fn texture(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, image: &PageImageHandle) -> Option<Uploaded> {
        self.textures.retain(|held| held.image.strong_count() > 0);
        if let Some(held) = self.textures.iter().find(|held| held.number == image.number()) {
            return held.texture.clone();
        }
        let texture = upload(device, queue, image.image());
        self.textures.push(PageTexture { number: image.number(), image: image.downgrade(), texture: texture.clone() });
        texture
    }
}

/// `image` as a texture of its first and only level.
fn upload(device: &wgpu::Device, queue: &wgpu::Queue, image: &PageImage) -> Option<Uploaded> {
    let limit = device.limits().max_texture_dimension_2d;
    match image {
        PageImage::Stored { format, size, bytes } => {
            let held = device.features().contains(format.required_features());
            if !held || size.iter().any(|side| *side > limit) {
                return None;
            }
            write_texture(device, queue, *format, *size, bytes)
        }
        PageImage::Rgba { size, bytes } => {
            let fitting = size.map(|side| side.min(limit));
            if fitting == *size {
                write_texture(device, queue, wgpu::TextureFormat::Rgba8Unorm, *size, bytes)
            } else {
                write_texture(device, queue, wgpu::TextureFormat::Rgba8Unorm, fitting, &nearest_copy(bytes, *size, fitting)?)
            }
        }
    }
}

fn write_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    size: [u32; 2],
    bytes: &[u8],
) -> Option<Uploaded> {
    let (across, down) = format.block_dimensions();
    let blocks = [size[0].div_ceil(across), size[1].div_ceil(down)];
    let row = blocks[0].checked_mul(format.block_copy_size(None)?)?;
    let bytes = bytes.get(..row as usize * blocks[1] as usize).filter(|bytes| !bytes.is_empty())?;
    // A texture of blocks has whole blocks; the shader stays inside `size`.
    let extent = wgpu::Extent3d { width: blocks[0] * across, height: blocks[1] * down, depth_or_array_layers: 1 };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("bitmap page image"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytes,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(blocks[1]) },
        extent,
    );
    Some(Uploaded { view: texture.create_view(&wgpu::TextureViewDescriptor::default()), size })
}

/// RGBA8 `from` texels large cut down to `to` for a device that cannot hold it:
/// the texel nearest each new texel's center, so the axis that fits keeps its
/// full resolution. `None` where `rgba` is too short.
fn nearest_copy(rgba: &[u8], from: [u32; 2], to: [u32; 2]) -> Option<Vec<u8>> {
    let texel = |at: u32, from: u32, to: u32| ((2 * u64::from(at) + 1) * u64::from(from) / (2 * u64::from(to))) as usize;
    let columns: Vec<usize> = (0..to[0]).map(|x| texel(x, from[0], to[0])).collect();
    let source = rgba.as_chunks::<4>().0;
    let mut copy = Vec::with_capacity(to[0] as usize * to[1] as usize * 4);
    for y in 0..to[1] {
        let start = texel(y, from[1], to[1]) * from[0] as usize;
        let row = source.get(start..start + from[0] as usize)?;
        for &x in &columns {
            copy.extend_from_slice(row.get(x)?);
        }
    }
    Some(copy)
}

/// `rect`'s left, top, right and bottom edge in the window's clip space.
fn clip_corners(rect: egui::Rect, screen: &ScreenDescriptor) -> [f32; 4] {
    let [width, height] = screen.size_in_pixels.map(|side| side as f32 / screen.pixels_per_point);
    let x = |at: f32| 2.0 * at / width - 1.0;
    let y = |at: f32| 1.0 - 2.0 * at / height;
    [x(rect.min.x), y(rect.min.y), x(rect.max.x), y(rect.max.y)]
}

/// `PageImage` of the shader, padded to the 16 bytes its largest member aligns to.
const UNIFORM_BYTES: usize = 64;

fn uniform_bytes(corners: [f32; 4], size: [u32; 2], channels: ChannelMask, linear_target: bool) -> [u8; UNIFORM_BYTES] {
    let weights = channels.weights();
    let mut bytes = [0u8; UNIFORM_BYTES];
    let words = corners // 0: corners
        .into_iter()
        .chain(weights.keep) // 16: keep
        .chain(size.map(|side| side as f32)) // 32: size
        .chain([weights.spread, weights.solid]) // 40: spread, 44: solid
        .map(f32::to_le_bytes)
        .chain([u32::from(linear_target).to_le_bytes()]); // 48: linear_target
    for (word, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *word = value;
    }
    bytes
}

/// Texels are read by coordinate, not sampled: the nearest one, as the canvas
/// has always shown them, and never past `size` into the rest of a last block.
/// The values are as stored, without an sRGB decode, because egui's colors
/// are too; a target that encodes by itself gets them decoded, as egui does it.
const SHADER: &str = r"
struct PageImage {
    corners: vec4<f32>,  // 0: left, top, right, bottom in clip space
    keep: vec4<f32>,     // 16
    size: vec2<f32>,     // 32: in texels
    spread: f32,         // 40
    solid: f32,          // 44
    linear_target: u32,  // 48
}

@group(0) @binding(0) var<uniform> page: PageImage;
@group(0) @binding(1) var page_texture: texture_2d<f32>;

struct Corner {
    @builtin(position) position: vec4<f32>,
    @location(0) at: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Corner {
    let at = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    var out: Corner;
    out.position = vec4<f32>(mix(page.corners.xy, page.corners.zw, at), 0.0, 1.0);
    out.at = at;
    return out;
}

fn linear_from_gamma(color: vec3<f32>) -> vec3<f32> {
    let lower = color / vec3<f32>(12.92);
    let higher = pow((color + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4));
    return select(higher, lower, color < vec3<f32>(0.04045));
}

@fragment
fn fs_main(in: Corner) -> @location(0) vec4<f32> {
    let texel = clamp(floor(in.at * page.size), vec2<f32>(0.0), page.size - vec2<f32>(1.0));
    let stored = textureLoad(page_texture, vec2<i32>(texel), 0);
    let alpha = page.keep.a * stored.a + page.solid;
    var color = (page.keep.rgb * stored.rgb + vec3<f32>(page.spread * stored.a)) * alpha;
    if page.linear_target != 0u {
        color = linear_from_gamma(color);
    }
    return vec4<f32>(color, alpha);
}
";

#[cfg(test)]
mod tests {
    use super::*;

    const RGB: ChannelMask = ChannelMask { red: true, green: true, blue: true, alpha: false };

    /// The shader's two lines on one texel.
    fn shown(mask: ChannelMask, stored: [u8; 4]) -> [u8; 4] {
        let ChannelWeights { keep, spread, solid } = mask.weights();
        let [r, g, b, a] = stored.map(|value| f32::from(value) / 255.0);
        [
            keep[0] * r + spread * a,
            keep[1] * g + spread * a,
            keep[2] * b + spread * a,
            keep[3] * a + solid,
        ]
        .map(|value| (value * 255.0).round() as u8)
    }

    #[test]
    fn the_channel_mask_supports_rgb_and_alpha_views() {
        let texel = [10, 20, 30, 40];
        assert_eq!(shown(RGB, texel), [10, 20, 30, 255]);
        assert_eq!(shown(ChannelMask { alpha: true, ..RGB }, texel), [10, 20, 30, 40]);
        assert_eq!(shown(ChannelMask { green: false, ..RGB }, texel), [10, 0, 30, 255]);
        let alpha = ChannelMask { red: false, green: false, blue: false, alpha: true };
        assert_eq!(shown(alpha, texel), [40, 40, 40, 255]);
        assert_eq!(shown(ChannelMask { alpha: false, ..alpha }, texel), [0, 0, 0, 255]);
    }

    /// The uniform block has the size and offsets the shader reads it at.
    #[test]
    fn the_uniform_block_is_laid_out_as_the_shader_reads_it() {
        let module = naga::front::wgsl::parse_str(SHADER).unwrap_or_else(|error| panic!("{}", error.emit_to_string(SHADER)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|error| panic!("{error:?}"));
        let (offsets, span) = module
            .types
            .iter()
            .find_map(|(_, ty)| match &ty.inner {
                naga::TypeInner::Struct { members, span } if ty.name.as_deref() == Some("PageImage") => {
                    Some((members.iter().map(|member| member.offset).collect::<Vec<_>>(), *span))
                }
                _ => None,
            })
            .expect("the shader has the block");
        assert_eq!(offsets, [0, 16, 32, 40, 44, 48]);
        assert_eq!(span as usize, UNIFORM_BYTES);

        let alpha = ChannelMask { red: false, green: false, blue: false, alpha: true };
        let bytes = uniform_bytes([1.0, 2.0, 3.0, 4.0], [5, 6], alpha, true);
        let float = |at: usize| f32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        assert_eq!([0, 4, 8, 12].map(float), [1.0, 2.0, 3.0, 4.0]);
        assert_eq!([16, 20, 24, 28].map(float), [0.0; 4]);
        assert_eq!([32, 36, 40, 44].map(float), [5.0, 6.0, 1.0, 1.0]);
        assert_eq!(bytes[48..52], [1, 0, 0, 0]);
    }

    #[test]
    fn an_image_over_the_window_reaches_its_clip_space_corners() {
        let screen = ScreenDescriptor { size_in_pixels: [800, 600], pixels_per_point: 2.0 };
        let whole = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(400.0, 300.0));
        assert_eq!(clip_corners(whole, &screen), [-1.0, 1.0, 1.0, -1.0]);
        let quarter = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(200.0, 150.0));
        assert_eq!(clip_corners(quarter, &screen), [-1.0, 1.0, 0.0, 0.0]);
    }

    /// Cut down for a smaller device, an image keeps the axis that fits, and
    /// takes the texel at each new one's center on the other.
    #[test]
    fn an_oversized_image_is_cut_down_by_nearest_texels() {
        let rgba: Vec<u8> = (0..16u8).flat_map(|i| [i % 8, i / 8, 0, 255]).collect();
        let copy = nearest_copy(&rgba, [8, 2], [4, 2]).unwrap();
        let texels: Vec<[u8; 4]> = copy.as_chunks::<4>().0.to_vec();
        assert_eq!(texels.iter().map(|texel| texel[0]).collect::<Vec<_>>(), [1, 3, 5, 7, 1, 3, 5, 7]);
        assert_eq!(texels.iter().map(|texel| texel[1]).collect::<Vec<_>>(), [0, 0, 0, 0, 1, 1, 1, 1]);
        assert!(nearest_copy(&rgba[..8], [8, 2], [4, 2]).is_none(), "a short image was read past its end");
    }
}
