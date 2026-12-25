//! The level shot and the start stills: a level loaded from an editing kit
//! and drawn through the engine's path (blam-render's `visible_level`, the
//! scene's game frame, the executor) with the host's editor overlays,
//! selection and input over it. Kit tests; the engine's own level kit tests
//! are blam-render's (`render::render`'s `level_tests`).
//!
//! The child modules `use super::*`: what the debug frame had in scope.


#[cfg(target_os = "macos")]
use blam_sim::camera::flying_camera::FlyingCamera;
#[cfg(target_os = "macos")]
use blam_sim::structures::structure_bsp_constants::ClusterReference;
#[cfg(target_os = "macos")]
use blam_sim::structures::structure_cluster_palettes::ClusterPaletteKind;
use blam_sim::visibility::visibility_collection::CameraClusterState;

use blam_render::render::render::{LevelMoment, advance_level, as_shown, draw_until_ready, scene_at};
use blam_render::render::render_debug_structure::DebugColour;
use blam_render::render::render_mesh::MeshId;
#[cfg(target_os = "macos")]
use blam_render::render::render_visibility::{camera_ray, instance_sphere};

#[cfg(any(target_os = "macos", windows))]
mod reach_cutouts;

/// Omit this placement's draw only. Other instances may share the mesh;
/// keep all instance and part indices stable for picking and comparison.
fn omit_part(scene: &mut blam_render::render::render_scene::Scene, instance: usize, part: usize) {
    let placed = &mut scene.instances[instance];
    let mut mesh = scene.meshes[placed.mesh.0 as usize].clone();
    mesh.desc.parts[part].index_count = 0;
    placed.mesh = MeshId(u32::try_from(scene.meshes.len()).expect("mesh count fits in u32"));
    scene.meshes.push(mesh);
}

/// A level shot through the app's own path (`visible_level`, the scene's
/// game frame, the executor), for looking at by eye: with
/// `BABOON_LEVEL_SHOT=<game id>:<scenario path>` (for example
/// `Halo3:levels\multi\riverworld\riverworld`), the camera from
/// `BABOON_LEVEL_CAMERA=x,y,z,yaw,pitch` (else the level's starting camera),
/// at the moment `BABOON_LEVEL_TIME` (seconds on the level's clock, a still:
/// 0 when unset), written upright to `BABOON_LEVEL_OUT` (a PNG path). Skips
/// without the shot and output. `BABOON_LEVEL_HDR=rgba16` uses an explicit
/// RGBA16F output for comparison at the same camera and time.
/// `BABOON_LEVEL_LAYERS_OFF=<comma list>` hides layers as the
/// panel's Layers menu does (`host::layers::Layer::key` names: `sky`,
/// `structure`, `objects`, `fog`, `post`…; `+visr` shows ODST's VISR).
/// `BABOON_LEVEL_DROP=<comma list>` removes the named stages verbatim.
/// On Reach, dropping `reach mask onto single pass` (entry 144) omits the
/// transfer from albedo to HDR. To isolate the mask, keep 144 and suppress
/// its mask writers; to inspect the forward draw before 144, read albedo
/// and normal rather than scene HDR.
/// `BABOON_LEVEL_SELECT=<subjects>` (`scenery:0`, `scenery[12]`, `pick:<n>`)
/// draws the editor's selection boxes over the shot, and
/// `BABOON_LEVEL_OVERLAYS=placements,opaque` every placement's box / no
/// see-through pass (P1-C).
#[cfg(all(test, target_os = "macos"))]
mod level_shot {
    use super::*;
    use blam_render::cache::cache_budget::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_render::rasterizer::{Gpu, GpuTexture, read_back_hdr, unpack_rg11b10};
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
    use blam_render::main::main_game::LevelRequest;
    use blam_render::main::main_game::load_level;
    use blam_render::render::render::run_frame;
    use blam_render::render::render_scene::Scene;
    use blam_render::render::render_stages::{ClearValues, FrameDesc, StageDesc, StageKind, StageView, TargetDesc, TargetFormats, TargetRef};
    use blam_render::render::render_structure::InstanceOrigin;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_sim::render::render_view::View;
    use blam_tags::game::GameId;

    const SIZE: [u32; 2] = [1280, 720];

    /// Select by raw BSP placement and part, or by scene index and part
    /// (for example for individual sky-model parts).
    fn shot_part(spec: &str, origins: &[InstanceOrigin], scene: &Scene) -> (u32, u32) {
        let fields: Vec<_> = spec.split(':').collect();
        let (instance, part) = match fields.as_slice() {
            [instance, part] => (instance.parse::<usize>().expect("scene instance index"), *part),
            [bsp, index, part] => {
                let origin = InstanceOrigin::Instance { bsp: bsp.parse().expect("BSP index"), index: index.parse().expect("BSP instance index") };
                let instance = origins.iter().position(|&candidate| candidate == origin).expect("BSP instance in scene");
                (instance, *part)
            }
            _ => panic!("expected <scene>:<part> or <bsp>:<instance>:<part>"),
        };
        let part: u32 = part.parse().expect("mesh part index");
        let mesh = scene.instances.get(instance).expect("scene instance").mesh;
        assert!((part as usize) < scene.meshes[mesh.0 as usize].desc.parts.len(), "mesh {mesh:?} has no part {part}");
        println!("part selector {spec}: instance {instance} {:?}, mesh {mesh:?}, part {part}", origins.get(instance));
        (u32::try_from(instance).expect("scene instance fits in u32"), part)
    }

    /// Replay the first world-transparent draw into a separate float
    /// target, retaining its visibility, camera, depth test and uniforms.
    /// Capture its destination just before the original stage.
    #[allow(clippy::too_many_arguments)]
    fn capture_first_transparent(
        gpu: &Gpu,
        targets: &SceneTargets,
        frame: &mut FrameDesc,
        scene: &Scene,
        view: &View,
        visible: &VisibleSet,
        instance: u32,
        part: u32,
    ) -> (blam_render::render::render::PlannedBatch, blam_render::render_methods::render_method_submit::EntryName) {
        use blam_render::rasterizer::rasterizer_states::BlendKey;
        use blam_render::render::render::plan_frame;

        let at = frame.stages.iter().position(|stage| stage.name == "transparents").expect("world transparents stage");
        let mut source = frame.stages[at].clone();
        assert!(source.depth_read_only && source.view.is_none() && source.targets.color == [TargetRef::Hdr], "expected the regular world transparents stage");
        let mesh = scene.instances[instance as usize].mesh;
        assert_eq!(scene.meshes[mesh.0 as usize].desc.parts.len(), 1, "source capture requires a single-part drawable");
        let formats = TargetFormats::for_output(gpu, frame, targets);
        let plan = plan_frame(&FrameDesc { stages: vec![source.clone()], ..FrameDesc::default() }, scene, visible, view, &formats);
        let batch = plan.stages[0].batches.first().expect("world-transparent draw");
        assert_eq!((batch.instance, batch.part, batch.count), (instance, part, 1), "source capture requires the first world-transparent draw");
        let entry = source.entry;
        let mut state = source.state_override.clone().unwrap_or_else(|| batch.pass.state.clone());
        println!("first transparent state: {state:?}, stencil ref {}", source.stencil_reference);
        let placement = visible.instances.iter().copied().find(|&(index, _)| index == instance).expect("visible transparent placement");
        source.view = Some(std::sync::Arc::new(StageView {
            view: *view,
            visible: Some(VisibleSet { instances: vec![placement], objects: Vec::new() }),
            viewport: None,
        }));
        // Keep the stage name so the replay gets the same atmosphere uniforms.
        let mut target = |name: &'static str| {
            let target = TargetRef::Frame(frame.targets.len() as u32);
            frame.targets.push(TargetDesc { name, format: wgpu::TextureFormat::Rgba16Float, size: None });
            target
        };
        let mut blended = source.clone();
        // The two direct copies follow the output format; the independent
        // source attachment keeps its RGBA16F alpha and coverage sentinel.
        let destination = target("transparent destination");
        let combined = target("transparent over destination");
        blended.targets.color = vec![combined];
        state.blend = [BlendKey::NONE; 4];
        // Capture the shader's source alpha even if its game pass masks it out.
        state.write_mask[0] = wgpu::ColorWrites::ALL.bits() as u8;
        source.state_override = Some(state);
        source.targets.color = vec![target("transparent source RGBA")];
        source.clear = Some(ClearValues { color: Some([0.0, 0.0, 0.0, -1.0]), ..ClearValues::default() });
        let copy = |target: TargetRef| StageDesc {
            name: "copy HDR for transparent probe",
            kind: StageKind::Copy { from: TargetRef::Hdr.index(), to: target.index() },
            ..StageDesc::default()
        };
        drop(frame.stages.splice(at..at, [copy(destination), copy(combined), source, blended]));
        (batch.clone(), entry)
    }

    /// The puddle's transparent material, independently evaluated from the
    /// submitted vertex records, draw constants and stored BC3 blocks.
    mod shoreline {
        use super::*;
        use blam_render::cache::texture_cache::OwnedTexture;
        use blam_render::rasterizer::rasterizer_sampler_state_cache::Filter;
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        use blam_render::rasterizer::TextureKind;
        use blam_render::render::render::PlannedBatch;
        use blam_render::render_methods::render_method_submit::{DrawContext, EntryName};
        use blam_tags::bitmap::{BitmapFormat, SubresourceOrder, subresource_offset};
        use blam_tags::math::floating_point_tools::half_to_f32;

        struct ColorMap {
            size: [u32; 2],
            mips: u32,
            order: SubresourceOrder,
            bytes: Vec<u8>,
        }

        impl ColorMap {
            fn bilinear(&self, level: u32, uv: [f32; 2]) -> Option<f32> {
                let [width, height] = self.size.map(|n| (n >> level).max(1));
                let base = subresource_offset(BitmapFormat::Dxt5, self.size[0], self.size[1], self.mips, 1, self.order, 0, level) as usize;
                // Normalized coordinates address texel centers. Wrap each
                // U tap; clamp each V tap, including across the mip tail.
                let xy = [uv[0] * width as f32 - 0.5, uv[1] * height as f32 - 0.5];
                let [x, y] = xy.map(|v| v.floor() as i32);
                let tap = |x: i32, y: i32| -> Option<f32> {
                    let x = x.rem_euclid(width as i32) as u32;
                    let y = y.clamp(0, height as i32 - 1) as u32;
                    let at = base + ((y / 4 * width.div_ceil(4) + x / 4) * 16) as usize;
                    let block = u64::from_le_bytes(self.bytes.get(at..at + 8)?.try_into().ok()?);
                    let a = (block & 255) as f32;
                    let b = ((block >> 8) & 255) as f32;
                    let index = ((block >> (16 + 3 * (4 * (y % 4) + x % 4))) & 7) as u32;
                    // BC3 alpha uses the first eight bytes; sRGB applies
                    // only to the RGB block. Ideal UNORM decode and filter.
                    let value = match index {
                        0 => a,
                        1 => b,
                        6 if a <= b => 0.0,
                        7 if a <= b => 255.0,
                        k => {
                            let steps = if a > b { 7.0 } else { 5.0 };
                            let t = (k - 1) as f32;
                            ((steps - t) * a + t * b) / steps
                        }
                    };
                    Some(value / 255.0)
                };
                let [fx, fy] = std::array::from_fn(|i| xy[i] - xy[i].floor());
                let top = lerp(tap(x, y)?, tap(x + 1, y)?, fx);
                let bottom = lerp(tap(x, y + 1)?, tap(x + 1, y + 1)?, fx);
                Some(lerp(top, bottom, fy))
            }
        }

        fn lerp(a: f32, b: f32, t: f32) -> f32 {
            a + (b - a) * t
        }

        /// Follow the selected GLSL's alias, rather than assuming a packed
        /// parameter register or texture-transform array slot.
        fn alias<'a>(source: &'a str, name: &str) -> Option<&'a str> {
            source.lines().find_map(|line| {
                let (lhs, rhs) = line.trim().strip_suffix(';')?.split_once(" = ")?;
                (lhs == name).then_some(rhs)
            })
        }

        fn cross(a: [f32; 2], b: [f32; 2]) -> f32 {
            a[0] * b[1] - a[1] * b[0]
        }

        fn sub(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
            [a[0] - b[0], a[1] - b[1]]
        }

        #[derive(Clone, Copy)]
        struct Vertex {
            world: [f32; 3],
            dz: f32,
            position_w: f32,
            uv: [f32; 2],
            clip: [f32; 4],
            screen: [f32; 2],
        }

        struct Triangle {
            indices: [u32; 3],
            vertices: [Vertex; 3],
            area: f32,
        }

        impl Triangle {
            fn barycentric(&self, pixel: [u32; 2]) -> [f32; 3] {
                let center = pixel.map(|v| v as f32 + 0.5);
                let [a, b, c] = self.vertices.map(|v| v.screen);
                [cross(sub(b, center), sub(c, center)), cross(sub(c, center), sub(a, center)), cross(sub(a, center), sub(b, center))].map(|w| w / self.area)
            }

            fn perspective(&self, weights: [f32; 3]) -> [f32; 3] {
                let weighted = std::array::from_fn(|i| weights[i] / self.vertices[i].clip[3]);
                let sum = weighted.iter().sum::<f32>();
                weighted.map(|w| w / sum)
            }

            fn uv(&self, pixel: [u32; 2]) -> [f32; 2] {
                let weights = self.perspective(self.barycentric(pixel));
                std::array::from_fn(|axis| (0..3).map(|i| weights[i] * self.vertices[i].uv[axis]).sum())
            }
        }

        /// Analyze one `BABOON_LEVEL_TIME` per shot; repeat at 0 and 5
        /// with the same upright pick. Read the source's -1 clear sentinel
        /// to distinguish a covered zero-opacity pixel from no fragment.
        #[allow(clippy::too_many_arguments)]
        pub(super) fn report(
            gpu: &Gpu,
            caches: &mut ResourceCaches,
            frame: &FrameDesc,
            scene: &Scene,
            view: &View,
            batch: &PlannedBatch,
            entry: EntryName,
            targets: &SceneTargets,
            pick: [u32; 2],
        ) -> Result<(), String> {
            let size = targets.size;
            let material = &scene.materials[batch.material.0 as usize].passes;
            let pass = &batch.pass;
            let selected_glsl = |stage| match material.stage(stage).map(|s| s.source) {
                Some(StageSource::Glsl { source, .. }) => Ok(source),
                _ => Err("selected stage is not GLSL"),
            };
            let vertex = selected_glsl(pass.vertex)?;
            let fragment = selected_glsl(pass.fragment.ok_or("no selected fragment stage")?)?;
            let interface = pass.interface.as_ref().ok_or("no selected pass interface")?;
            let instances = [batch.instance];
            let draw = DrawContext { stage: "transparents", view, scene, instance: batch.instance, instances: &instances, mesh: batch.mesh, part: batch.part, pass };
            let mut bindings: Vec<_> = interface.textures.iter().collect();
            bindings.sort_by_key(|binding| binding.binding);
            let slot = bindings.iter().position(|binding| binding.name == "color_mapTexture").ok_or("no selected color_mapTexture")?;
            let textures = material.draw_textures(entry, &draw);
            let color = textures.get(slot).ok_or("no color map binding")?;
            let name = color.source.describe().ok_or("color map has no bitmap identity")?;
            let bitmap = name.rsplit(['\\', '/']).next().unwrap_or(&name);
            if !["ca_zan_water_beach_diff #0", "ca_zan_water_beach_diff.bitmap #0"].contains(&bitmap) {
                return Err(format!("different color map: {name}"));
            }
            // Guard this transcription against fallback/variant changes.
            // srf_ca_water_zan -> rigid single pass -> alpha survives fog,
            // exposure/output gamma (the exposure alpha factors below are 1).
            if !["single_pass_per_pixel_rigid_vs", "deform_rigid", "l_wave_x_warp_amt", "l_wave_y", "gl_Position.y = -gl_Position.y", "vs_view_view_projection_matrix *"]
                .iter().all(|&marker| vertex.contains(marker))
                || !["single_pass_per_pixel_default_ps", "g_color_map_transform", "color_mapTexture_lod_bias", "l_color_map_uv", "sample2DGamma", "l_shader_data.alpha", "ApplyExposureSelfIllum", "texture(sampler2D"]
                    .iter().all(|&marker| fragment.contains(marker))
            {
                return Err("selected GLSL does not match the puddle transcription (inspect BABOON_LEVEL_PICK_DUMP)".to_owned());
            }
            let sampler = color.sampler;
            if sampler.filter != Filter::Trilinear || sampler.anisotropy != 1
                || sampler.address[..2] != [wgpu::AddressMode::Repeat, wgpu::AddressMode::ClampToEdge]
            {
                return Err(format!("unsupported color-map sampler {sampler:?}"));
            }
            let OwnedTexture::Bitmap { format: BitmapFormat::Dxt5, kind: TextureKind::D2, width, height, mips, order, bytes, .. } = color.source.load()? else {
                return Err("bound color map is not a 2D BC3 bitmap".to_owned());
            };
            if [width, height] != [1024, 512] || mips == 0 {
                return Err(format!("unexpected color map extent {width}x{height}, {mips} levels"));
            }
            let map = ColorMap { size: [width, height], mips: mips.min(width.ilog2() + 1), order, bytes };
            let layout = interface.block.as_ref().ok_or("no selected uniform block")?;
            let block = material.draw_uniforms(entry, &draw);
            let member = |name: &str| {
                layout.members.iter().find(|m| m.name == name).ok_or_else(|| format!("no submitted {name}"))
            };
            let float = |at: usize| {
                block.get(at..at + 4).map(|b| f32::from_le_bytes(b.try_into().expect("four bytes")))
                    .ok_or_else(|| format!("short uniform block at {at}"))
            };
            let vector = |name: &str, index: usize| -> Result<[f32; 4], String> {
                let m = member(name)?;
                if index >= m.count.max(1) as usize {
                    return Err(format!("no row {index} of {name}"));
                }
                let at = m.offset as usize + index * m.stride.max(16) as usize;
                Ok([float(at)?, float(at + 4)?, float(at + 8)?, float(at + 12)?])
            };
            let wave = |name: &str| {
                let rhs = alias(&vertex, name).ok_or_else(|| format!("no selected vertex alias {name}"))?;
                let (param, lane) = rhs.rsplit_once('.').ok_or_else(|| format!("unsupported {name} alias {rhs}"))?;
                let lane = ["x", "y", "z", "w"].iter().position(|&component| component == lane).ok_or_else(|| format!("unsupported lane in {rhs}"))?;
                Ok::<_, String>(vector(param, 0)?[lane])
            };
            let transform_alias = alias(&fragment, "g_color_map_transform").ok_or("no selected color transform alias")?;
            let transform_index = transform_alias.strip_prefix("ps_material_shader_transforms[").and_then(|s| s.strip_suffix(']'))
                .and_then(|s| s.parse::<usize>().ok()).ok_or_else(|| format!("unsupported color transform alias {transform_alias}"))?;
            let transform = vector("ps_material_shader_transforms", transform_index)?;
            let transformed_uv = |uv: [f32; 2]| std::array::from_fn(|i| uv[i] * transform[i] + transform[2 + i]);
            let lod_bias = float(member("color_mapTexture_lod_bias")?.offset as usize)?;
            let time = vector("vs_time", 0)?[0];
            let [warp_frequency, warp, x_frequency, x_speed, x_scale, y_frequency, y_speed, y_scale] = [
                wave("g_wave_x_warp_frequency")?, wave("g_wave_x_warp")?, wave("g_wave_x_frequency")?, wave("g_wave_x_speed")?,
                wave("g_wave_x_scale")?, wave("g_wave_y_frequency")?, wave("g_wave_y_speed")?, wave("g_wave_y_scale")?,
            ];
            let phase = time / 600.0;
            let phase = phase - phase.floor();
            let scale = vector("vs_mesh_position_compression_scale", 0)?;
            let offset = vector("vs_mesh_position_compression_offset", 0)?;
            let mesh_uv = vector("vs_mesh_uv_compression_scale_offset", 0)?;
            let model = [vector("vs_model_skinning_matrices", 0)?, vector("vs_model_skinning_matrices", 1)?, vector("vs_model_skinning_matrices", 2)?];
            let vp_at = member("vs_view_view_projection_matrix")?.offset as usize;
            let vp = block.get(vp_at..vp_at + 64).ok_or("short submitted projection matrix")?;
            let vp: Vec<f32> = vp.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
            let exposure = [vector("ps_view_exposure", 0)?[3], vector("ps_view_self_illum_exposure", 0)?[3]];
            if exposure != [1.0; 2] {
                return Err(format!("unsupported alpha exposure factors {exposure:?}"));
            }

            let mesh = &scene.meshes[batch.mesh.0 as usize].desc;
            let part = &mesh.parts[batch.part as usize];
            if mesh.layout != blam_render::render_methods::render_method_submit_halo4::h4_level_layout()
                || batch.key.state.primitive().topology != wgpu::PrimitiveTopology::TriangleList
            {
                return Err("selected draw does not use H4 level records and triangle lists".to_owned());
            }
            let vertices: Vec<_> = mesh.vertices.chunks_exact(mesh.layout.stride as usize).map(|record| {
                let value = |i: usize| f32::from_le_bytes(record[i * 4..i * 4 + 4].try_into().expect("four vertex bytes"));
                let [x, y, z] = std::array::from_fn(|i| value(i) * scale[i] + offset[i]);
                let wave_x = (((x + (y * warp_frequency).sin() * warp) * x_frequency + phase * x_speed).sin() + 1.0) * x_scale;
                let wave_y = ((x * y_frequency).cos() * (y * y_frequency + phase.sin() * y_speed).cos() + 1.0) * y_scale;
                let position_w = value(3);
                let dz = wave_y * wave_x * position_w;
                let world = model.map(|row| row[0] * x + row[1] * y + row[2] * (z + dz) + row[3]);
                let clip: [f32; 4] = std::array::from_fn(|r| vp[r] * world[0] + vp[4 + r] * world[1] + vp[8 + r] * world[2] + vp[12 + r]);
                // Draw flips clip Y; wgpu then maps NDC to storage rows
                // down. Keep this coordinate system for the derivative quad.
                let screen = [(1.0 + clip[0] / clip[3]) * size[0] as f32 * 0.5, (1.0 + clip[1] / clip[3]) * size[1] as f32 * 0.5];
                let uv = std::array::from_fn(|i| value(8 + i) * mesh_uv[i] + mesh_uv[2 + i]);
                Vertex { world, dz, position_w, uv, clip, screen }
            }).collect();
            let start = part.index_start as usize;
            let mut eye_crossings = 0;
            let primitive = batch.key.state.primitive();
            let triangles: Vec<_> = mesh.indices[start..start + part.index_count as usize].as_chunks::<3>().0.iter().filter_map(|&indices| {
                let verts = indices.map(|index| vertices[index as usize]);
                if verts.iter().any(|v| v.clip[3] <= 0.0) {
                    eye_crossings += 1;
                    return None;
                }
                let [a, b, c] = verts.map(|v| v.screen);
                let area = cross(sub(b, a), sub(c, a));
                // In storage (Y down), a positive signed area is clockwise.
                let front = (area > 0.0) == (primitive.front_face == wgpu::FrontFace::Cw);
                if area == 0.0 || primitive.cull_mode == Some(if front { wgpu::Face::Front } else { wgpu::Face::Back }) {
                    return None;
                }
                Some(Triangle { indices, vertices: verts, area })
            }).collect();
            let bc_native = gpu.has(wgpu::Features::TEXTURE_COMPRESSION_BC);
            println!("shoreline t={time} (shot time {}): {name}, {width}x{height} BC3, {} levels, native BC {bc_native}, transform {transform:?}, mesh UV scale/offset {mesh_uv:?}, LOD bias {lod_bias}, sampler {sampler:?}; skipped {eye_crossings} triangles with w <= 0", scene.constants.view.time, map.mips);

            let resolved = frame.targets_for_output(gpu, targets);
            let hdr_format = targets.hdr.texture.format();
            let mut read = |name, expected| -> Result<Vec<u16>, String> {
                let (_, &(format, extent, ordinal)) = frame.targets.iter().zip(&resolved)
                    .find(|(target, _)| target.name == name)
                    .ok_or_else(|| format!("no {name} target"))?;
                if extent != size || format != expected {
                    return Err(format!("unsupported {name} readback {format:?} {extent:?}"));
                }
                let texture = caches.meshes.frame.target_nth(gpu, format, extent, ordinal);
                Ok(read_back_hdr(gpu, &texture))
            };
            let source = read("transparent source RGBA", wgpu::TextureFormat::Rgba16Float)?;
            let destination = read("transparent destination", hdr_format)?;
            let blended = read("transparent over destination", hdr_format)?;
            let texel = |buffer: &[u16], [x, y]: [u32; 2]| {
                let at = ((y * size[0] + x) * 4) as usize;
                std::array::from_fn::<_, 4, _>(|i| half_to_f32(buffer[at + i]))
            };
            let storage = |[x, y]: [u32; 2]| [x, size[1] - 1 - y];
            let covered = |p| texel(&source, storage(p))[3] >= 0.0;
            let candidates = |pixel| {
                triangles.iter().filter_map(move |tri| {
                    let weights = tri.barycentric(pixel);
                    let depth: f32 = (0..3).map(|i| weights[i] * tri.vertices[i].clip[2] / tri.vertices[i].clip[3]).sum();
                    (weights.iter().all(|&w| w >= 0.0) && (0.0..=1.0).contains(&depth)).then_some((tri, weights, depth))
                })
            };
            let straight_alpha_rgb = batch.key.state.blend[0].state().is_some_and(|b| {
                b.color.src_factor == wgpu::BlendFactor::SrcAlpha
                    && b.color.dst_factor == wgpu::BlendFactor::OneMinusSrcAlpha
                    && b.color.operation == wgpu::BlendOperation::Add
            });
            let sample = |upright| -> Result<(), String> {
                let pixel = storage(upright);
                let rgba = texel(&source, pixel);
                let dst = texel(&destination, pixel);
                let over = texel(&blended, pixel);
                println!("shoreline t={time} upright {upright:?} storage {pixel:?}: covered {}, source {rgba:?}, destination {dst:?}, blended {over:?}", covered(upright));
                let hits: Vec<_> = candidates(pixel).collect();
                let [(tri, weights, depth)] = hits.as_slice() else {
                    println!("shoreline t={time} {upright:?}: {} projected candidates; no unique opacity sample", hits.len());
                    return Ok(());
                };
                let weights = tri.perspective(*weights);
                let world: [f32; 3] = std::array::from_fn(|axis| (0..3).map(|i| weights[i] * tri.vertices[i].world[axis]).sum());
                let mesh_uv = tri.uv(pixel);
                let uv = transformed_uv(mesh_uv);
                // Implicit LOD estimate from the storage-space 2x2 quad.
                // Interpolation extrapolates this same primitive to helper
                // lanes even when the adjacent pixel is outside the mesh.
                let [x, y] = pixel;
                let color_uv = |p| transformed_uv(tri.uv(p));
                let dx = sub(color_uv([x | 1, y]), color_uv([x & !1, y]));
                let dy = sub(color_uv([x, y | 1]), color_uv([x, y & !1]));
                let footprint = |v: [f32; 2]| (v[0] * width as f32).hypot(v[1] * height as f32);
                // Adapters can approximate implicit LOD and native BC3
                // interpolation. Report the residual, not a bitwise gate.
                let min_lod = sampler.lod[0].map_or(0.0, f32::from);
                let max_lod = sampler.lod[1].map_or(32.0, f32::from).max(min_lod);
                let lod = (footprint(dx).max(footprint(dy)).log2() + lod_bias).clamp(min_lod, max_lod).min((map.mips - 1) as f32);
                let lower = lod.floor() as u32;
                let upper = lod.ceil() as u32;
                let a = map.bilinear(lower, uv).ok_or("missing BC3 alpha block")?;
                let b = map.bilinear(upper, uv).ok_or("missing BC3 alpha block")?;
                let alpha = lerp(a, b, lod.fract());
                let delta = covered(upright).then_some(rgba[3] - alpha);
                let vertex_w = tri.vertices.map(|v| v.position_w);
                let dz = tri.vertices.map(|v| v.dz);
                println!("shoreline t={time} {upright:?}: triangle {:?}, world {world:?}, NDC depth {depth:.7}, barycentrics {weights:?}, vertex W {vertex_w:?}, wave dz {dz:?}", tri.indices);
                println!("shoreline t={time} {upright:?}: mesh UV {mesh_uv:?} -> color UV {uv:?}, dUV {dx:?}/{dy:?}, estimated LOD {lod:.6} ({lower}:{a:.6}, {upper}:{b:.6}), CPU alpha {alpha:.6}, GPU minus CPU alpha {delta:?}");
                if straight_alpha_rgb && covered(upright) {
                    let packed = hdr_format == wgpu::TextureFormat::Rg11b10Ufloat;
                    for (name, a) in [("GPU", rgba[3]), ("CPU", alpha)] {
                        let expected = std::array::from_fn::<_, 3, _>(|i| lerp(dst[i], rgba[i], a));
                        let residual = std::array::from_fn::<_, 3, _>(|i| over[i] - expected[i]);
                        println!("shoreline t={time} {upright:?}: {hdr_format:?} blended RGB residual with {name} alpha {residual:?}");
                        if packed && expected.iter().all(|v| v.is_finite()) {
                            // Use the already-rounded destination and the independent
                            // RGBA16F source. Express the storage error in packed ULPs
                            // without assuming the backend's blend rounding direction.
                            let ulps = std::array::from_fn::<_, 3, _>(|i| {
                                let value = expected[i].max(0.0);
                                let mantissa_bits = [6, 6, 5][i];
                                let exponent = ((value.to_bits() >> 23) & 0xff) as i32 - 127;
                                (over[i] - value) / 2.0f32.powi(exponent.max(-14) - mantissa_bits)
                            });
                            println!("shoreline t={time} {upright:?}: blended RGB residual in packed ULPs with {name} alpha {ulps:?}");
                        }
                    }
                }
                Ok(())
            };
            sample(pick)?;
            // Find the closest covered/uncovered pair on the same column
            // or row. Showing both destinations controls for a pre-existing
            // step underneath the puddle; a hole/depth reject stays labeled
            // as uncovered rather than being assumed to be a mesh edge.
            let mut edge = None;
            for axis in [1, 0] {
                for step in [-1i64, 1] {
                    let mut a = pick;
                    let limit = if step < 0 { pick[axis] } else { size[axis] - 1 - pick[axis] };
                    for distance in 1..=limit {
                        let mut b = pick;
                        b[axis] = (i64::from(pick[axis]) + step * i64::from(distance)) as u32;
                        if covered(a) != covered(b) {
                            let outside = if covered(a) { b } else { a };
                            let mesh_edge = eye_crossings == 0 && candidates(storage(outside)).next().is_none();
                            let score = (!mesh_edge, distance);
                            if edge.is_none_or(|(best, _, _)| score < best) {
                                edge = Some((score, a, b));
                            }
                            break;
                        }
                        a = b;
                    }
                }
            }
            if let Some(((maybe_occluded, _), a, b)) = edge {
                let kind = if maybe_occluded { "coverage transition; geometric exterior unconfirmed" } else { "coverage transition consistent with exposed geometry edge" };
                println!("shoreline t={time}: {kind} {a:?} / {b:?} (CPU coverage excludes depth/stencil and raster edge rules)");
                if a != pick { sample(a)?; }
                if b != pick { sample(b)?; }
            } else {
                println!("shoreline t={time}: no adjacent coverage transition on pick row or column");
            }
            Ok(())
        }
    }

    /// F18 diagnostic (see `level_shot`'s `BABOON_LEVEL_PICK`): part `part`
    /// of `instance`'s passes `entries` (entry, stage name) as the executor
    /// draws them.
    fn pick_lit_pass(
        scene: &Scene,
        view: &View,
        instance: u32,
        part: u32,
        entries: &[(blam_render::render_methods::render_method_submit::EntryName, &'static str)],
    ) {
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        use blam_render::render_methods::render_method_submit::DrawContext;
        use blam_render::render::render::vertex_kind;
        let dump = std::env::var("BABOON_LEVEL_PICK_DUMP").ok();
        let placed = &scene.instances[instance as usize];
        let Some(mesh_part) = scene.meshes[placed.mesh.0 as usize].desc.parts.get(part as usize) else { return };
        let passes = &scene.materials[mesh_part.material.0 as usize].passes;
        println!("pick: instance {instance} part {part} material {:?} lighting {:?} pick {:?} tags {:?} cluster {:?} vertex {:?}", mesh_part.material, placed.lighting, placed.pick, placed.tags, placed.cluster, vertex_kind(placed.tags));
        let stride = scene.meshes[placed.mesh.0 as usize].desc.layout.stride.max(1) as usize;
        println!("pick: mesh {:?}: {} vertices, {} indices", placed.mesh, scene.meshes[placed.mesh.0 as usize].desc.vertices.len() / stride, scene.meshes[placed.mesh.0 as usize].desc.indices.len());
        // H4-VALHALLA: a decal's two calls (`games::halo4::decals`) list
        // too, so a decal's pass and block print as a structure part's do.
        for &(entry, stage) in entries {
            let Some(pass) = passes.pass(entry, vertex_kind(placed.tags)) else {
                println!("pick: {entry:?}: no pass");
                continue;
            };
            let instances = [instance];
            let draw = DrawContext { stage, view, scene, instance, instances: &instances, mesh: placed.mesh, part, pass: &pass };
            let Some(interface) = &pass.interface else { continue };
            let mut bindings: Vec<_> = interface.textures.iter().collect();
            bindings.sort_by_key(|binding| binding.binding);
            let bound = passes.draw_textures(entry, &draw);
            for (k, binding) in bindings.iter().enumerate() {
                println!("pick: {entry:?} texture {} ({:?}, slot {}) bound to {:?}", binding.name, binding.kind, binding.sampler_slot, bound.get(k).map(|t| (&t.key, t.sampler, t.source.describe())));
            }
            let block = passes.draw_uniforms(entry, &draw);
            if let Some(layout) = &interface.block {
                for m in &layout.members {
                    let floats = (m.count.max(1) as usize * 4).min(36);
                    let values: Vec<f32> = (0..floats).filter_map(|k| block.get(m.offset as usize + 4 * k..m.offset as usize + 4 * k + 4)).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
                    println!("pick: {entry:?} block {} ({:?}, count {}) at {}: {values:?}", m.name, m.ty, m.count, m.offset);
                }
            }
            if let Some(dir) = &dump {
                for (kind, id) in [("vs", Some(pass.vertex)), ("ps", pass.fragment)] {
                    if let Some(StageSource::Glsl { source, .. }) = id.and_then(|id| passes.stage(id)).map(|stage| stage.source) {
                        let path = format!("{dir}/{}_{kind}.glsl", stage.replace(' ', "_"));
                        std::fs::write(&path, &*source).expect("the dump directory is writable");
                        println!("pick: wrote {path}");
                    }
                }
            }
        }
    }

    fn linear_srgb_texel([r, g, b, a]: [f32; 4]) -> [f32; 4] {
        use blam_tags::math::color_math::srgb_to_linear;
        [srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b), a]
    }

    fn rgb10a2_texel(bytes: &[u8]) -> ([u32; 4], [f32; 4]) {
        let word = u32::from_le_bytes(bytes.try_into().expect("a packed RGB10A2 texel"));
        let codes = [word & 1023, (word >> 10) & 1023, (word >> 20) & 1023, word >> 30];
        let [r, g, b, a] = codes.map(|code| code as f32);
        (codes, [r / 1023.0, g / 1023.0, b / 1023.0, a / 3.0])
    }

    /// `BABOON_LEVEL_PICK_TERMS` (see its use in [`level_shot`]).
    #[allow(clippy::too_many_arguments)]
    fn pick_terms(
        gpu: &Gpu,
        caches: &mut ResourceCaches,
        frame: &blam_render::render::render_stages::FrameDesc,
        targets: &SceneTargets,
        size: [u32; 2],
        spec: &str,
        loaded: &blam_render::main::main_game::LoadedLevel,
        view: &blam_sim::render::render_view::View,
        camera: &FlyingCamera,
        picked: Option<(u32, u32, [u32; 3])>,
        game: GameId,
    ) {
        use blam_render::render::views::render_player_view_halo4::STATIC_LIGHTING;
        use blam_tags::math::floating_point_tools::half_to_f32;
        use blam_render::rasterizer::rasterizer_readback::read_back;
        use blam_render::render_methods::render_method_submit::DrawContext;
        use blam_render::render::render_instance::InstanceLighting;
        use blam_render::render::render::vertex_kind;
        let v: Vec<f32> = spec.split(',').map(|n| n.trim().parse().expect("a number")).collect();
        let (px, py) = (v[0].max(0.0) as u32, v[1].max(0.0) as u32);
        let texel = |texture: &wgpu::Texture, extent: [u32; 2]| -> Result<Vec<f32>, String> {
            // The level frame draws upside down (the translated stages
            // negate `gl_Position.y`; the composite turns it upright), so
            // the picked pixel's row is counted from the bottom.
            let (x, y) = ((px * extent[0] / size[0].max(1)).min(extent[0] - 1), extent[1] - 1 - (py * extent[1] / size[1].max(1)).min(extent[1] - 1));
            let format = texture.format();
            let Some(bytes_per) = format.block_copy_size(None).filter(|_| format.block_dimensions() == (1, 1)) else { return Err(format!("{format:?} unread")) };
            let bytes = read_back(gpu, texture, wgpu::TextureAspect::All, 0, 0).expect("the texture reads back");
            let at = ((y * extent[0] + x) * bytes_per) as usize;
            let Some(b) = bytes.get(at..at + bytes_per as usize) else { return Err("out of range".to_owned()) };
            use wgpu::TextureFormat as F;
            Ok(match format {
                F::Rg11b10Ufloat => unpack_rg11b10(u32::from_le_bytes([b[0], b[1], b[2], b[3]])).map(half_to_f32).to_vec(),
                F::Rgba16Float => b.as_chunks::<2>().0.iter().map(|h| half_to_f32(u16::from_le_bytes(*h))).collect(),
                F::Rgba16Unorm => b.as_chunks::<2>().0.iter().map(|v| f32::from(u16::from_le_bytes(*v)) / 65535.0).collect(),
                F::Rgba32Float | F::R32Float | F::Rg32Float => b.as_chunks::<4>().0.iter().map(|f| f32::from_le_bytes(*f)).collect(),
                F::Rgba8Unorm | F::R8Unorm | F::Rg8Unorm => b.iter().map(|&c| f32::from(c) / 255.0).collect(),
                F::Bgra8Unorm => [b[2], b[1], b[0], b[3]].map(|c| f32::from(c) / 255.0).to_vec(),
                // As a shader's fetch reads it: the colour linear, the alpha
                // as stored.
                F::Rgba8UnormSrgb => linear_srgb_texel([b[0], b[1], b[2], b[3]].map(|c| f32::from(c) / 255.0)).to_vec(),
                F::Bgra8UnormSrgb => linear_srgb_texel([b[2], b[1], b[0], b[3]].map(|c| f32::from(c) / 255.0)).to_vec(),
                F::Rgb10a2Unorm => rgb10a2_texel(b).1.to_vec(),
                other => return Err(format!("{other:?} unread")),
            })
        };
        let mut read: std::collections::HashMap<&str, Vec<f32>> = std::collections::HashMap::new();
        let hdr = texel(&targets.hdr.texture, targets.size);
        println!("terms at ({px}, {py}): scene hdr {:?} {hdr:?}", targets.hdr.texture.format());
        if let Ok(values) = hdr {
            read.insert("scene hdr", values);
        }
        for (target, (format, extent, ordinal)) in frame.targets.iter().zip(frame.targets_for_output(gpu, targets)) {
            let texture = caches.meshes.frame.target_nth(gpu, format, extent, ordinal);
            let values = texel(&texture.texture, extent);
            println!("terms at ({px}, {py}): {} {format:?} {values:?}", target.name);
            if let Ok(values) = values {
                read.insert(target.name, values);
            }
        }
        let Some((instance, part, tri)) = picked else { return };
        let scene = &loaded.scene.scene;
        let placed = &scene.instances[instance as usize];
        println!("terms: instance {instance} part {part} lighting {:?} triangle {tri:?}", placed.lighting);
        let InstanceLighting::PerVertex { bsp, offset } = placed.lighting else { return };
        let desc = &scene.meshes[placed.mesh.0 as usize].desc;
        let vertices = (desc.vertices.len() / desc.layout.stride.max(1) as usize) as u32;
        let provider = crate::core::source::store::loose_tags(&crate::core::test_kits::kit_tags(game), game, &crate::core::bundled::locate_definitions_root());
        let sampling = blam_sim::geometry::geometry_sampling_halo4::halo4_sampling_load(&provider, &loaded.level, &[]);
        let Some(ao) = sampling.bsp(bsp).and_then(|b| b.texels.per_vertex_ao.as_ref()) else {
            println!("terms: BSP {bsp} has no per-vertex AO texture");
            return;
        };
        let fetch = |index: u32| ao.texel(0, (offset + index) % 1024, (offset + index) / 1024);
        for index in tri {
            println!("terms: vertex {index}: AO texel {} = {:?}", offset + index, fetch(index));
        }
        let all: Vec<[f32; 4]> = (0..vertices).filter_map(fetch).collect();
        let range = |c: usize| all.iter().fold((f32::MAX, f32::MIN), |(lo, hi), t| (lo.min(t[c]), hi.max(t[c])));
        println!("terms: mesh of {vertices} vertices reads texels {offset}..{}: x {:?} y {:?} z {:?}", offset + vertices, range(0), range(1), range(2));
        // The static lighting pass's block as the draw binds it, by name.
        let Some(mesh_part) = desc.parts.get(part as usize) else { return };
        let passes = &scene.materials[mesh_part.material.0 as usize].passes;
        let Some(pass) = passes.pass(STATIC_LIGHTING, vertex_kind(placed.tags)) else { return };
        let Some(layout) = pass.interface.as_ref().and_then(|i| i.block.clone()) else { return };
        let instances = [instance];
        let draw = DrawContext { stage: "static lighting", view, scene, instance, instances: &instances, mesh: placed.mesh, part, pass: &pass };
        let block = passes.draw_uniforms(STATIC_LIGHTING, &draw);
        let member = |name: &str| -> Vec<f32> {
            let Some(m) = layout.members.iter().find(|m| m.name == name) else { return Vec::new() };
            let floats = match m.ty {
                blam_shade::interface::ValueType::Mat3 => 12,
                _ => m.count.max(1) as usize * 4,
            };
            (0..floats).filter_map(|k| block.get(m.offset as usize + 4 * k..m.offset as usize + 4 * k + 4)).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
        };
        let uint = |name: &str| member(name).first().is_some_and(|f| f.to_bits() != 0);
        // `static_per_vertex_ao_default_ps` (mode 13), its diffuse terms on
        // the CPU from what the draw binds and the frame targets hold (the
        // vertex texels averaged over the picked triangle), so the specular
        // and anything unaccounted for is the HDR's remainder.
        let (Some(albedo), Some(normal), Some(mask), Some(hdr)) = (read.get("albedo"), read.get("normal"), read.get("shadow_mask"), read.get("scene hdr")) else { return };
        let axis = member("ps_worldspace_normal_axis");
        let vmf = member("ps_lighting_constants");
        let sh = member("ps_model_sh_lighting");
        let exposure = member("ps_view_exposure");
        let scale = member("ps_bsp_lightmap_scale_constants");
        let sun_direction = member("ps_floating_shadow_light_direction");
        let sun_intensity = member("ps_floating_shadow_light_intensity");
        let compress = member("vs_mesh_lightmap_compress_constant");
        if axis.len() < 12 || vmf.len() < 16 || sh.len() < 32 || exposure.is_empty() || scale.len() < 2 || sun_direction.len() < 3 || sun_intensity.len() < 3 || compress.len() < 4 {
            println!("terms: the static lighting block lacks a member mode 13 reads");
            return;
        }
        // `DecodeWorldspaceNormal`: the view-space normal times the axis
        // (`n * M`: n's components weight M's columns).
        let e = [normal[0] - 512.0 / 1023.0, normal[1] - 512.0 / 1023.0];
        let f = e[0] * e[0] + e[1] * e[1];
        let g = [(16.0 - 64.0 * f).max(0.0).sqrt(), 1.0 - 8.0 * f];
        let n_view = [e[0] * g[0], e[1] * g[0], g[1]];
        let n: [f32; 3] = std::array::from_fn(|c| n_view[0] * axis[c * 4] + n_view[1] * axis[c * 4 + 1] + n_view[2] * axis[c * 4 + 2]);
        // The varying at the pixel: the vertex texels weighted by the
        // picked ray's hit (world-space barycentrics, which perspective-
        // correct interpolation reproduces), not their mean.
        let weights = {
            use blam_render::render::render_structure::mesh_vertex_position;
            use blam_tags::math::matrix_math::transform_point;
            let ndc = [(px as f32 + 0.5) / size[0] as f32 * 2.0 - 1.0, 1.0 - (py as f32 + 0.5) / size[1] as f32 * 2.0];
            let (o, d) = camera_ray(camera, size, ndc);
            let c: [[f32; 3]; 3] = std::array::from_fn(|k| transform_point(&placed.transform, mesh_vertex_position(desc, tri[k] as usize)));
            use blam_tags::math::real_math::minus as sub;
            use blam_tags::math::real_math::cross;
            use blam_tags::math::real_math::dot;
            let normal = cross(sub(c[1], c[0]), sub(c[2], c[0]));
            let t = dot(normal, sub(c[0], o)) / dot(normal, d);
            let p = [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t];
            let area = dot(normal, normal).max(1e-20);
            let w = |a: [f32; 3], b: [f32; 3]| dot(cross(sub(b, a), sub(p, a)), normal) / area;
            [w(c[1], c[2]), w(c[2], c[0]), w(c[0], c[1])]
        };
        let texels: Vec<[f32; 4]> = tri.iter().filter_map(|&i| fetch(i)).collect();
        let mean = |c: usize| if texels.len() == 3 { (0..3).map(|k| texels[k][c] * weights[k]).sum::<f32>() } else { 0.0 };
        println!("terms: barycentrics {weights:?}");
        let (ao_x, visibility, ao_z) = (mean(0), mean(1) * 2.0, mean(2));
        let analytic = ao_x + compress[3] * vmf[7];
        let lobe = |k: usize| -> [f32; 3] {
            let c = &vmf[k * 8..k * 8 + 4];
            let factor = ((0.488_602_5 * (c[0] * n[0] + c[1] * n[1] + c[2] * n[2]) + 0.282_094_8 * c[3]) * sh[31]).clamp(0.0, 1.0);
            std::array::from_fn(|i| vmf[k * 8 + 4 + i] * visibility * factor)
        };
        let floating = uint("ps_boolean_using_floating_sun");
        let shadow_term = (mask[1] + scale[1]).clamp(0.0, 1.0);
        let saved = if floating { analytic } else { 0.0 };
        let lobe0 = lobe(0).map(|v| v * (shadow_term + (1.0 - shadow_term) * saved));
        let lobe1 = lobe(1);
        let nb = [n[0], n[1], n[2], 1.0];
        let vb = [n[0] * n[1], n[1] * n[2], n[2] * n[2], n[2] * n[0]];
        let dot4 = |r: usize, x: [f32; 4]| (0..4).map(|k| sh[r * 4 + k] * x[k]).sum::<f32>();
        let vc = n[0] * n[0] - n[1] * n[1];
        let sh_term: [f32; 3] = std::array::from_fn(|i| (dot4(i, nb) + dot4(3 + i, vb) + sh[24 + i] * vc) * visibility);
        let sun_on = sun_intensity[..3].iter().any(|v| *v != 0.0);
        let sun_scalar = if floating { analytic } else { analytic * mask[2] };
        let n_dot_l = (-(sun_direction[0] * n[0] + sun_direction[1] * n[1] + sun_direction[2] * n[2])).clamp(0.0, 1.0);
        let sun: [f32; 3] = std::array::from_fn(|i| if sun_on { n_dot_l * sun_scalar * ao_z * sun_intensity[i] / std::f32::consts::PI } else { 0.0 });
        let diffuse: [f32; 3] = std::array::from_fn(|i| lobe0[i] + lobe1[i] + sh_term[i] + sun[i]);
        let lit: [f32; 3] = std::array::from_fn(|i| diffuse[i] * albedo[i] * exposure[0]);
        println!("terms: mode 13 at normal {n:?}: AO x {ao_x:.3} visibility {visibility:.3} AO {ao_z:.3}, floating sun {floating}");
        println!("terms: lobe 0 {lobe0:?} lobe 1 {lobe1:?} SH {sh_term:?} sun {sun:?} (analytic scalar {analytic:.3})");
        println!("terms: diffuse {diffuse:?} × albedo × exposure {:.4} = {lit:?}; the HDR holds {:?}: remainder {:?}", exposure[0], &hdr[..3], [hdr[0] - lit[0], hdr[1] - lit[1], hdr[2] - lit[2]]);
        println!("terms: HDR ÷ (albedo × exposure) per channel {:?} against the diffuse sum {diffuse:?}", std::array::from_fn::<f32, 3, _>(|i| hdr[i] / (albedo[i] * exposure[0]).max(1e-9)));
    }

    #[test]
    fn level_shot() {
        // `BABOON_LEVEL_SIZE=<w>x<h>`: the view size (a Retina viewport); 1280 × 720 by default.
        let size: [u32; 2] = std::env::var("BABOON_LEVEL_SIZE").ok().and_then(|s| s.split_once('x').and_then(|(w, h)| Some([w.trim().parse().ok()?, h.trim().parse().ok()?]))).unwrap_or(SIZE);
        let (Ok(wanted), Ok(out)) = (std::env::var("BABOON_LEVEL_SHOT"), std::env::var("BABOON_LEVEL_OUT")) else {
            eprintln!("skip: BABOON_LEVEL_SHOT / BABOON_LEVEL_OUT not set");
            return;
        };
        let (game, scenario) = wanted.split_once(':').expect("<game id>:<scenario path>");
        let game = GameId::ALL.iter().copied().find(|g| format!("{g:?}") == game).expect("a game id such as Halo3");
        let Some(gpu) = blam_render::harness::device::gpu_for("level_shot") else { return };
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        let rgba16 = std::env::var("BABOON_LEVEL_HDR").as_deref() == Ok("rgba16");
        let shot_targets = |frame: &FrameDesc| {
            if rgba16 { SceneTargets::new(gpu, size) } else { SceneTargets::for_frame(gpu, size, frame) }
        };
        // `BABOON_LEVEL_FIRST=<game id>:<scenario path>`: that level loaded,
        // drawn from its starting camera through the same caches and
        // dropped before the shot's level loads, as the app opens one level
        // after another (H2-ZANZ: a key naming a freed image's address must
        // not hand the next level that image's texture).
        if let Ok(first) = std::env::var("BABOON_LEVEL_FIRST") {
            use blam_render::render::render_layer_filter::LevelLayers;
            use blam_render::render::render_layer_filter::layered_frame;
            use blam_render::render::render_layer_filter::visible_level_layered;
            let (first_game, first_scenario) = first.split_once(':').expect("BABOON_LEVEL_FIRST=<game id>:<scenario path>");
            let first_game = GameId::ALL.iter().copied().find(|g| format!("{g:?}") == first_game).expect("a game id such as Halo2");
            let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: crate::core::test_kits::kit_tags(first_game),
                kit_root: None,
                game: first_game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: first_scenario.to_owned(),
                document: None,
                selection: None,
            };
            let first_loaded = load_level(request).expect("the first level loads");
            let first_camera = first_loaded.start_camera();
            let mut first_state = CameraClusterState::default();
            let first_visible = visible_level_layered(&first_loaded.level, &first_loaded.scene, &first_camera, size, false, &mut first_state, LevelLayers::ALL_ON);
            advance_level(&first_loaded.scene, &first_camera, size, LevelMoment::still(0.0));
            let first_timed = scene_at(&first_loaded.scene.scene, 0.0);
            let first_frame = layered_frame(&first_loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
            let first_targets = shot_targets(&first_frame);
            let first_stats = draw_until_ready(gpu, &first_frame, &first_timed, &first_visible.visible, &mut caches, &first_camera.view(size), &first_targets);
            println!("first level {first}: {} draws, {} textures cached", first_stats.draws, caches.textures.store.len());
            drop(first_loaded);
        }
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: crate::core::test_kits::kit_tags(game),
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            // `BABOON_LEVEL_BSP=<i>`: that BSP alone (the panel's "BSP i"),
            // else `BABOON_LEVEL_ZONE_SET=<i>`: that zone set (the panel's
            // "Zone set i"), else the initial selection.
            selection: std::env::var("BABOON_LEVEL_BSP")
                .ok()
                .map(|i| blam_sim::scenario::scenario_zone_sets::BspSelection::SingleBsp(i.trim().parse().expect("BABOON_LEVEL_BSP: a BSP index")))
                .or_else(|| {
                    std::env::var("BABOON_LEVEL_ZONE_SET")
                        .ok()
                        .map(|i| blam_sim::scenario::scenario_zone_sets::BspSelection::ZoneSet(i.trim().parse().expect("BABOON_LEVEL_ZONE_SET: a zone set index")))
                }),
        };
        // `BABOON_LEVEL_NOT_AUTOMATICALLY=1`: Sapien's `not automatically`
        // option (scripted placements created too, the menus' flag).
        let not_automatically = std::env::var("BABOON_LEVEL_NOT_AUTOMATICALLY").is_ok_and(|v| v == "1");
        let creation = blam_sim::objects::object_placement::CreationOptions { not_automatically, ..Default::default() };
        let loaded = blam_render::main::main_game::load_level_with(request, &creation).expect("the level loads");
        let mut camera = loaded.start_camera();
        if let Ok(spec) = std::env::var("BABOON_LEVEL_CAMERA") {
            let v: Vec<f32> = spec.split(',').map(|n| n.trim().parse().expect("a number")).collect();
            camera.position.x = v[0];
            camera.position.y = v[1];
            camera.position.z = v[2];
            camera.yaw = v[3];
            camera.pitch = v[4];
        }
        // `BABOON_LEVEL_GAME_FOV=1`: the app's field of view for the game
        // (the Camera card's default), not the free camera's 70°.
        if std::env::var("BABOON_LEVEL_GAME_FOV").is_ok_and(|v| v == "1") {
            camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(game), None, size);
        }
        // `BABOON_LEVEL_FOV_X=<radians>`: a horizontal field of view (as the
        // game's camera files store it), converted at the view's aspect.
        if let Some(fov_x) = std::env::var("BABOON_LEVEL_FOV_X").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
            camera.fov_y = 2.0 * ((fov_x * 0.5).tan() * size[1] as f32 / size[0] as f32).atan();
        }
        println!("camera {:?} yaw {} pitch {}", camera.position, camera.yaw, camera.pitch);
        use blam_render::render::render_layer_filter::Layer;
        use blam_render::render::render_layer_filter::LevelLayers;
        use blam_render::render::render_layer_filter::available_layers;
        use blam_render::render::render_layer_filter::layered_frame;
        use blam_render::render::render_layer_filter::visible_level_layered;
        let layers = std::env::var("BABOON_LEVEL_LAYERS_OFF").map_or(LevelLayers::ALL_ON, |list| LevelLayers::parse_off(&list).expect("BABOON_LEVEL_LAYERS_OFF"));
        let available = available_layers(&loaded.scene);
        let hidden: Vec<&str> = Layer::ALL.into_iter().filter(|&l| !layers.shown(l)).map(Layer::key).collect();
        let offered: Vec<&str> = Layer::ALL.into_iter().filter(|&l| available.has(l)).map(Layer::key).collect();
        println!("layers hidden {hidden:?}, VISR {}; the level offers {offered:?} (VISR {})", layers.visr, available.visr);
        let mut state = CameraClusterState::default();
        let all = std::env::var("BABOON_LEVEL_ALL").is_ok_and(|v| v == "1");
        let visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, size, all, &mut state, layers);
        // `BABOON_LEVEL_PARTITION=<instance>`: the object partition of that
        // instance's object (every instance sharing its pick), its location
        // and the clusters that list it, and whether each was drawn.
        if let Ok(spec) = std::env::var("BABOON_LEVEL_PARTITION") {
            let wanted: usize = spec.trim().parse().expect("BABOON_LEVEL_PARTITION: an instance index");
            let scene = &loaded.scene.scene;
            let pick = scene.instances[wanted].pick;
            let partition = loaded.scene.walk.objects(&loaded.level, scene);
            println!("partition: {} objects, {} outside, {} overflowed", partition.objects, partition.outside, partition.overflowed);
            for (i, instance) in scene.instances.iter().enumerate().filter(|(i, inst)| *i == wanted || inst.pick == pick) {
                let listed: Vec<u16> = partition.clusters.iter().filter(|(_, l)| l.contains(&(i as u32))).map(|(k, _)| k.1).collect();
                println!(
                    "partition instance {i}: tags {:?} cluster {:?} pick {:?} sphere {:?} location {:?} listed in {listed:?} drawn {}",
                    instance.tags,
                    instance.cluster,
                    instance.pick,
                    instance_sphere(scene, i as u32),
                    partition.location.get(&(i as u32)),
                    visible.visible.instances.iter().any(|(v, _)| *v as usize == i)
                );
            }
        }
        let time: f32 = std::env::var("BABOON_LEVEL_TIME").ok().map_or(0.0, |t| t.trim().parse().expect("BABOON_LEVEL_TIME: seconds"));
        advance_level(&loaded.scene, &camera, size, LevelMoment::still(time));
        // A still holds effects and exposure fixed. To isolate the H4
        // sheet history, evaluate the same stationary view for an explicit
        // number of game ticks, leaving all other clocks at the still time.
        if let Ok(ticks) = std::env::var("BABOON_LEVEL_PATCHY_TICKS") {
            let ticks: u32 = ticks.parse().expect("BABOON_LEVEL_PATCHY_TICKS: unsigned tick count");
            let layer = loaded.scene.halo4.as_ref().and_then(|part| part.patchy_fog.as_ref()).expect("a level with H4 patchy fog");
            let view = camera.view(size);
            let cluster = visible.start.map(|c| (c.bsp, c.cluster));
            let dt = 1.0 / blam_sim::game::game_rules::game_tick_rate(loaded.level.scenario.game).unwrap();
            layer.constants(&view, cluster).expect("active fog at the camera");
            for _ in 0..ticks {
                layer.advance(dt);
                layer.constants(&view, cluster).expect("active fog at the camera");
            }
            println!("patchy fog: {ticks} stationary ticks of {dt}s");
        }
        let mut timed = scene_at(&loaded.scene.scene, time);
        // Inspect a specific draw even when the CPU ray hits another part
        // first. Omission zeroes only the selected part's draw range in a
        // private mesh copy, keeping instance and part indices stable.
        let selected_part = std::env::var("BABOON_LEVEL_PART").ok().map(|spec| shot_part(&spec, &loaded.scene.origins, &timed));
        let omitted_part = std::env::var("BABOON_LEVEL_OMIT_PART").ok().map(|spec| shot_part(&spec, &loaded.scene.origins, &timed));
        if let Some((instance, part)) = omitted_part {
            omit_part(&mut timed, instance as usize, part as usize);
        }
        println!("time {time} s");
        let build_frame = || {
            let mut frame = layered_frame(&loaded.scene, DebugColour::Game, layers);
            if std::env::var("BABOON_LEVEL_RED_CLEAR").is_ok_and(|v| v == "1") {
                for stage in frame.stages.iter_mut().filter(|s| s.name.ends_with(" clear")) {
                    if let Some(clear) = stage.clear.as_mut() {
                        clear.color = Some([1.0, 0.0, 0.0, 1.0]);
                    }
                }
            }
            if let Ok(names) = std::env::var("BABOON_LEVEL_DROP") {
                frame.stages.retain(|s| !names.split(',').any(|n| s.name == n));
            }
            // `BABOON_LEVEL_COPY_FROM=<n>`: Halo 3's albedo copy reads frame
            // target `n` instead (1: the normal target), so with the lit
            // stages dropped the shot shows that target.
            if let Ok(n) = std::env::var("BABOON_LEVEL_COPY_FROM") {
                let n: u32 = n.trim().parse().expect("BABOON_LEVEL_COPY_FROM: a frame target index");
                for stage in frame.stages.iter_mut().filter(|s| s.name == blam_render::render::views::render_player_view::ALBEDO_COPY) {
                    stage.targets.inputs = vec![blam_render::render::render_stages::TargetRef::Frame(n)];
                }
            }
            frame
        };
        let mut frame = build_frame();
        // Keep the game output even when a probe drops the lighting stage.
        let game_frame = loaded.scene.frame(DebugColour::Game);
        let mut targets = shot_targets(&game_frame);
        println!("scene HDR: {:?} (device-resolved default {:?})", targets.hdr.texture.format(), game_frame.hdr_format(gpu));
        for stage in &frame.stages {
            println!("stage {:?} {:?} tags {:?} entry {:?}", stage.name, stage.kind, stage.select.tags, stage.entry.0);
        }
        let sky = visible.visible.instances.iter().filter(|(i, _)| loaded.scene.scene.instances[*i as usize].tags.intersects(blam_render::render::render_instance::DrawableTags::SKY)).count();
        let skies = loaded.scene.scene.instances.iter().filter(|i| i.tags.intersects(blam_render::render::render_instance::DrawableTags::SKY)).count();
        println!("sky instances: {sky} visible of {skies}");
        if let Some(halo3) = &loaded.scene.halo3 {
            println!("halo3 frame skies {:?}, view sky {:?}, scenario skies {}", halo3.frame.skies, halo3.state.view().sky, loaded.level.scenario.skies.len());
            println!("attached to sky 0: {:?}", loaded.level.portals.clusters_attached_to_sky(0));
            println!("visible clusters: {:?}", visible.clusters);
            for bsp in &loaded.level.bsps {
                let n = bsp.structure.clusters.len() as u16;
                let row: Vec<Option<i16>> = (0..n).map(|c| loaded.level.portals.visible_sky(ClusterReference { bsp: bsp.index, cluster: c })).collect();
                println!("bsp {:?} visible_sky per cluster: {:?}", bsp.index, row);
            }
            println!("zone set pvs present: {}", loaded.level.portals.zone_set_pvs.is_some());
            for (i, inst) in loaded.scene.scene.instances.iter().enumerate().filter(|(_, i)| i.tags.intersects(blam_render::render::render_instance::DrawableTags::SKY)) {
                println!("  sky instance {i}: tags {:?}, visible {}", inst.tags, visible.visible.instances.iter().any(|(v, _)| *v as usize == i));
            }
        }
        let mut picked_nearest: Option<(f32, u32, u32, [u32; 3])> = None;
        // F15-STRIP diagnostic: `BABOON_LEVEL_PICK=px,py` lists every
        // triangle the pixel's ray meets (nearest first) with its mesh part
        // and material.
        if let Ok(spec) = std::env::var("BABOON_LEVEL_PICK") {
            use blam_render::render::render_picking::ray_triangle;
            use blam_render::render::render_structure::mesh_vertex_position;
            use blam_tags::math::matrix_math::transform_point;
            let v: Vec<f32> = spec.split(',').map(|n| n.trim().parse().expect("a number")).collect();
            let ndc = [(v[0] + 0.5) / size[0] as f32 * 2.0 - 1.0, 1.0 - (v[1] + 0.5) / size[1] as f32 * 2.0];
            let (o, d) = camera_ray(&camera, size, ndc);
            let scene = &timed;
            let mut hits = Vec::new();
            // `BABOON_LEVEL_PICK_ALL=1`: every instance of the scene, drawn
            // or not (REACH-REGRESS: what the walk left out).
            let candidates: Vec<u32> =
                if std::env::var("BABOON_LEVEL_PICK_ALL").is_ok_and(|v| v == "1") { (0..scene.instances.len() as u32).collect() } else { visible.instance_indices() };
            for &i in &candidates {
                let Some(instance) = scene.instance_now(i) else { continue };
                let desc = &scene.meshes[instance.mesh.0 as usize].desc;
                if desc.stream_instances().is_some() {
                    continue;
                }
                for (p, part) in desc.parts.iter().enumerate() {
                    let start = part.index_start as usize;
                    let end = (start + part.index_count as usize).min(desc.indices.len());
                    for (t, tri) in desc.indices.get(start..end).unwrap_or(&[]).as_chunks::<3>().0.iter().enumerate() {
                        let c: [[f32; 3]; 3] = std::array::from_fn(|k| transform_point(&instance.transform, mesh_vertex_position(desc, tri[k] as usize)));
                        let Some(dist) = ray_triangle(o, d, c) else { continue };
                        let e1 = [c[1][0] - c[0][0], c[1][1] - c[0][1], c[1][2] - c[0][2]];
                        let e2 = [c[2][0] - c[0][0], c[2][1] - c[0][1], c[2][2] - c[0][2]];
                        let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
                        let facing = (n[0] * d[0] + n[1] * d[1] + n[2] * d[2]) / l;
                        let origin = loaded.scene.origins.get(i as usize).copied();
                        let path = loaded.scene.halo3.as_ref().and_then(|h| h.material_origin.get(part.material.0 as usize).copied()).and_then(|(bsp, local)| {
                            loaded.level.bsps.iter().find(|b| b.index == bsp).and_then(|b| b.structure.materials.get(usize::from(local))).map(|m| m.path.clone())
                        });
                        if picked_nearest.is_none_or(|(d, _, _, _)| dist < d) {
                            picked_nearest = Some((dist, i, p as u32, *tri));
                        }
                        // H3-RECT: `BABOON_LEVEL_PICK_VERTS=1` adds each
                        // vertex's whole record (as f32s) and the instance's
                        // lighting.
                        let records = if std::env::var("BABOON_LEVEL_PICK_VERTS").is_ok_and(|v| v == "1") {
                            let stride = desc.layout.stride as usize;
                            let floats = |v: u32| -> Vec<f32> {
                                desc.vertices.get(v as usize * stride..(v as usize + 1) * stride).unwrap_or(&[]).as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
                            };
                            format!(" lighting {:?} stride {stride} records {:?}", instance.lighting, tri.map(floats))
                        } else {
                            String::new()
                        };
                        // REACH-REGRESS: the instance's fade rule and the
                        // alpha the visible set carries for it.
                        let shown = visible.visible.instances.iter().find(|(v, _)| *v == i).map(|(_, a)| *a);
                        hits.push((
                            dist,
                            format!(
                                "inst {i} {origin:?} tags {:?} part {p} kind {:?} tri {t} n·d {facing:.3} mat {:?} {path:?} fade {:?} alpha here {:?} cluster {:?} visible alpha {shown:?} verts {c:?}{records}",
                                instance.tags,
                                part.kind,
                                part.material,
                                instance.fade,
                                blam_render::render::render_visibility::instance_sphere(scene, i).map(|sphere| instance.fade.alpha(&camera.view(size), &sphere)),
                                instance.cluster
                            ),
                        ));
                    }
                }
            }
            hits.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (dist, line) in hits.iter().take(12) {
                println!("hit {dist:.5}: {line}");
            }
        }
        let view = camera.view(size);
        // `BABOON_LEVEL_ORDER=<stage name>:<instance,…>`: where each listed
        // instance's draws fall in that stage's planned order (of how many).
        if let Ok(spec) = std::env::var("BABOON_LEVEL_ORDER") {
            let (name, list) = spec.split_once(':').expect("BABOON_LEVEL_ORDER=<stage>:<instances>");
            let wanted: Vec<u32> = list.split(',').map(|n| n.trim().parse().expect("an instance")).collect();
            let formats = TargetFormats::for_output(gpu, &frame, &targets);
            for stage in frame.stages.iter().filter(|s| s.name == name) {
                let plan = blam_render::render::render::plan_frame(&FrameDesc { stages: vec![stage.clone()], ..FrameDesc::default() }, &timed, &visible.visible, &view, &formats);
                let batches = &plan.stages[0].batches;
                for &w in &wanted {
                    let at: Vec<usize> = batches.iter().enumerate().filter(|(_, b)| b.instance == w).map(|(k, _)| k).collect();
                    println!("order {name}: instance {w} (cluster {:?}) at {at:?} of {}", loaded.scene.scene.instances[w as usize].cluster, batches.len());
                }
            }
        }
        // F18 diagnostic: the picked part's Halo 4 lit pass as the executor
        // draws it: the instance's lighting, each texture binding's key, the
        // block's lighting members; `BABOON_LEVEL_PICK_DUMP=<dir>` writes the
        // pass's stages there.
        if let Some((instance, part)) = selected_part.or(picked_nearest.map(|(_, instance, part, _)| (instance, part))) {
            use blam_render::render::views::render_player_view as halo3_level_frame;
            use blam_render::render::views::render_player_view_halo4 as halo4_level_frame;
            use blam_render::effects::decals_halo4::{H4_DECAL_ALBEDO, H4_DECAL_LIT};
            if loaded.scene.reach.is_some() {
                use blam_render::render::views::render_player_view_reach as reach_level_frame;
                let entries = [(reach_level_frame::ALBEDO, "albedo"), (reach_level_frame::STATIC_LIGHTING, "static lighting")];
                pick_lit_pass(&timed, &view, instance, part, &entries);
            } else if loaded.scene.halo4.is_some() {
                let entries = [
                    (halo4_level_frame::ALBEDO, "albedo"),
                    (halo4_level_frame::STATIC_LIGHTING, "static lighting"),
                    (halo4_level_frame::TRANSPARENT, "transparents"),
                    (H4_DECAL_ALBEDO, "decals"),
                    (H4_DECAL_LIT, "decals post lighting"),
                ];
                pick_lit_pass(&timed, &view, instance, part, &entries);
            } else if loaded.scene.halo3.is_some() {
                // BRIGHT (f16): a Halo 3 part's albedo and lit passes.
                let entries = [
                    (halo3_level_frame::ALBEDO, "halo3 albedo"),
                    (halo3_level_frame::STATIC_LIGHTING, "halo3 static lighting"),
                    (halo3_level_frame::TRANSPARENT, halo3_level_frame::TRANSPARENTS_STAGE),
                ];
                pick_lit_pass(&timed, &view, instance, part, &entries);
            }
        }
        let read_exposure = |caches: &mut ResourceCaches, frame: &FrameDesc| {
            blam_render::render::camera_fx_settings::read_exposure(gpu, caches, frame, &targets)
        };
        // Halo 3's auto exposure, settled as an unchanging view converges
        // (`ExposureMeter::settle`); `BABOON_LEVEL_EXPOSURE=start` holds the
        // starting target instead, the picture before metering.
        if let Some(halo3) = &loaded.scene.halo3
            && std::env::var("BABOON_LEVEL_EXPOSURE").map_or(true, |v| v != "start")
        {
            let start = halo3.state.view().camera_fx.stops();
            let settled = halo3.state.settle_exposure(|e| {
                let frame = build_frame();
                draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &targets);
                let measured = read_exposure(&mut caches, &frame);
                println!("exposure: drawn at {e:.3} stops, the surface reads {measured:?}");
                measured
            });
            println!("exposure: starting {start:.3} stops, settled {settled:?}");
            frame = build_frame();
        }
        // Reach's, the same way (`ReachPart::settle_exposure`).
        if let Some(reach) = &loaded.scene.reach
            && std::env::var("BABOON_LEVEL_EXPOSURE").map_or(true, |v| v != "start")
        {
            let start = reach.view_camera_fx().stops();
            let settled = reach.settle_exposure(|e| {
                let frame = build_frame();
                draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &targets);
                let measured = read_exposure(&mut caches, &frame);
                println!("exposure: drawn at {e:.3} stops, the surface reads {measured:?}");
                measured
            });
            println!("exposure: starting {start:.3} stops, settled {settled:?}");
            frame = build_frame();
        }
        // Halo 4's and H2AMP's (`Halo4Part::settle_exposure`, H4-EXPOSURE).
        if let Some(halo4) = &loaded.scene.halo4
            && std::env::var("BABOON_LEVEL_EXPOSURE").map_or(true, |v| v != "start")
        {
            let start = halo4.lighting.exposure.stops();
            let settled = halo4.settle_exposure(|e| {
                let frame = build_frame();
                draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &targets);
                let measured = read_exposure(&mut caches, &frame);
                println!("exposure: drawn at {e:.3} stops, the surface reads {measured:?}");
                measured
            });
            println!("exposure: starting {start:.3} stops, settled {settled:?}, view {:.3}", halo4.lighting.exposure.stops());
            frame = build_frame();
        }
        let part_source = if std::env::var("BABOON_LEVEL_PART_SOURCE").as_deref() == Ok("1") {
            let (instance, part) = selected_part.expect("BABOON_LEVEL_PART_SOURCE requires BABOON_LEVEL_PART");
            assert!(loaded.scene.halo4.is_some() && omitted_part != selected_part, "source capture requires an included H4/H2AMP part");
            Some(capture_first_transparent(gpu, &targets, &mut frame, &timed, &view, &visible.visible, instance, part))
        } else {
            None
        };
        let mut stats = Default::default();
        for _ in 0..60 {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot") });
            // The placed cloth at the shot's moment (`advance_level`).
            loaded.scene.cloth.write(gpu, &mut caches.meshes, &timed);
            stats = run_frame(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &mut encoder, &targets);
            gpu.queue.submit([encoder.finish()]);
            caches.end_frame();
            if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        println!("{} draws, {} waiting, {} failed, {} without pass, {} missing textures, errors {:?}", stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.missing_textures, stats.errors);
        // Issue 18: what the frame binds against the device's buffer limits.
        println!(
            "uniforms: binding {} bytes (device {}), {} bytes a frame; records {} bytes (storage binding {}); {} bind groups refused",
            caches.meshes.frame.uniforms.binding_size(),
            gpu.limits.max_uniform_buffer_binding_size,
            stats.uniform_bytes,
            stats.record_bytes,
            gpu.limits.max_storage_buffer_binding_size,
            stats.bind_groups_refused
        );
        if let Some((batch, entry)) = part_source
            && let Ok(spec) = std::env::var("BABOON_LEVEL_PICK")
        {
            let (x, y) = spec.split_once(',').expect("BABOON_LEVEL_PICK=px,py");
            let pixel = [x, y].map(|v| v.trim().parse::<f32>().expect("a pixel coordinate"));
            if pixel.iter().zip(targets.size).all(|(&v, n)| v >= 0.0 && v < n as f32 && v.fract() == 0.0) {
                if let Err(why) = shoreline::report(gpu, &mut caches, &frame, &timed, &view, &batch, entry, &targets, pixel.map(|v| v as u32)) {
                    println!("shoreline t={time}: CPU opacity unavailable: {why}");
                }
            } else {
                println!("shoreline t={time}: CPU opacity needs an in-bounds integer BABOON_LEVEL_PICK");
            }
        }
        // H4-VALHALLA diagnostic: `BABOON_LEVEL_PICK_TERMS=1` with
        // `BABOON_LEVEL_PICK=px,py`: the picked pixel's value in the scene's
        // HDR target and in every frame target (albedo, normal, shadow
        // mask, …), and for a per-vertex lit Halo 4 instance the per-vertex
        // AO texels its triangle's vertices fetch
        // (`sample_lightprobe_texture_565_ao_vs`: texel `offset + index`,
        // `(i % 1024, i / 1024)`; x the sun scalar, y the visibility (× 2 in
        // the shader), z the AO) with the range over its whole mesh: the
        // terms of the lit sum, told apart.
        if std::env::var("BABOON_LEVEL_PICK_TERMS").is_ok_and(|v| v == "1")
            && let Ok(spec) = std::env::var("BABOON_LEVEL_PICK")
        {
            pick_terms(gpu, &mut caches, &frame, &targets, size, &spec, &loaded, &view, &camera, picked_nearest.map(|(_, i, p, tri)| (i, p, tri)), game);
        }
        // F15 H2-BRIDGE diagnostic: `BABOON_LEVEL_TEXELS=x,y[;x,y…]` prints
        // each pixel's texel in the HDR and LDR targets and in every frame
        // target of the frame's size (rows as the targets store them).
        // sRGB also shows the shader's decoded value, and RGB10A2 shows
        // both the normalized lanes and their integer codes.
        if let Ok(spec) = std::env::var("BABOON_LEVEL_TEXELS") {
            use blam_tags::math::floating_point_tools::half_to_f32;
            use blam_render::rasterizer::rasterizer_readback::read_back;
            use wgpu::TextureFormat as F;
            let pixels: Vec<[u32; 2]> = spec
                .split(';')
                .map(|p| {
                    let v: Vec<u32> = p.split(',').map(|n| n.trim().parse().expect("BABOON_LEVEL_TEXELS: x,y")).collect();
                    [v[0], v[1]]
                })
                .collect();
            let report = |name: &str, texture: &GpuTexture| {
                let format = texture.format;
                let decode: fn(&[u8]) -> [f32; 4] = match format {
                    F::Rg11b10Ufloat => |b| unpack_rg11b10(u32::from_le_bytes([b[0], b[1], b[2], b[3]])).map(half_to_f32),
                    F::Rgba16Float => |b| std::array::from_fn(|lane| half_to_f32(u16::from_le_bytes([b[lane * 2], b[lane * 2 + 1]]))),
                    F::Rgba32Float => |b| std::array::from_fn(|lane| f32::from_le_bytes(b[lane * 4..lane * 4 + 4].try_into().unwrap())),
                    F::Rgba8Unorm | F::Rgba8UnormSrgb => |b| [b[0], b[1], b[2], b[3]].map(|c| f32::from(c) / 255.0),
                    F::Bgra8Unorm | F::Bgra8UnormSrgb => |b| [b[2], b[1], b[0], b[3]].map(|c| f32::from(c) / 255.0),
                    F::Rgb10a2Unorm => |b| rgb10a2_texel(b).1,
                    _ => {
                        println!("texels {name}: format {format:?} not read");
                        return;
                    }
                };
                let stride = format.block_copy_size(None).expect("a colour texel size") as usize;
                let bytes = read_back(gpu, &texture.texture, wgpu::TextureAspect::All, 0, 0).expect("the texture reads back");
                let (width, height) = (texture.texture.width(), texture.texture.height());
                for &[x, y] in &pixels {
                    let texel = (x < width && y < height).then(|| {
                        let at = (y as usize * width as usize + x as usize) * stride;
                        &bytes[at..at + stride]
                    });
                    let values = texel.map(decode);
                    println!("texel {name} ({format:?}) at ({x}, {y}): {values:?}");
                    if let (Some(b), Some(stored)) = (texel, values) {
                        match format {
                            F::Rgba8UnormSrgb | F::Bgra8UnormSrgb => println!("  stored bytes: {b:?}; shader-linear RGBA: {:?}", linear_srgb_texel(stored)),
                            F::Rgb10a2Unorm => println!("  stored RGBA codes: {:?}", rgb10a2_texel(b).0),
                            _ => {}
                        }
                    }
                }
            };
            report("scene hdr", &targets.hdr);
            report("scene ldr", &targets.ldr);
            for (target, (format, extent, ordinal)) in frame.targets.iter().zip(frame.targets_for_output(gpu, &targets)) {
                if extent != targets.size {
                    continue;
                }
                let texture = caches.meshes.frame.target_nth(gpu, format, extent, ordinal);
                report(target.name, &texture);
            }
        }
        // H3-RECT diagnostic: `BABOON_LEVEL_NONFINITE=1` scans the HDR
        // target and the frame's float targets for non-finite texels (a
        // NaN or infinity the bloom spreads into a block-edged rectangle).
        if std::env::var("BABOON_LEVEL_NONFINITE").is_ok_and(|v| v == "1") {
            use blam_tags::math::floating_point_tools::half_to_f32;
            use blam_render::rasterizer::rasterizer_readback::read_back;
            let scan = |name: &str, texels: &[f32], width: u32| {
                let mut count = 0usize;
                let mut bbox = [u32::MAX, u32::MAX, 0, 0];
                let mut max = 0f32;
                for (i, px) in texels.as_chunks::<4>().0.iter().enumerate() {
                    if px.iter().any(|v| !v.is_finite()) {
                        let (x, y) = (i as u32 % width, i as u32 / width);
                        if count < 8 {
                            println!("  {name}: non-finite {px:?} at ({x}, {y})");
                        }
                        count += 1;
                        bbox = [bbox[0].min(x), bbox[1].min(y), bbox[2].max(x), bbox[3].max(y)];
                    } else {
                        max = max.max(px[0].max(px[1]).max(px[2]));
                    }
                }
                println!("non-finite {name}: {count} texels, bbox {bbox:?}, largest finite {max}");
            };
            let hdr: Vec<f32> = read_back_hdr(gpu, &targets.hdr).into_iter().map(half_to_f32).collect();
            scan("scene hdr", &hdr, targets.size[0]);
            for (target, (format, extent, ordinal)) in frame.targets.iter().zip(frame.targets_for_output(gpu, &targets)) {
                let texture = caches.meshes.frame.target_nth(gpu, format, extent, ordinal);
                let texels: Vec<f32> = match format {
                    wgpu::TextureFormat::Rg11b10Ufloat | wgpu::TextureFormat::Rgba16Float => read_back_hdr(gpu, &texture).into_iter().map(half_to_f32).collect(),
                    wgpu::TextureFormat::Rgba32Float => read_back(gpu, &texture.texture, wgpu::TextureAspect::All, 0, 0).expect("the texture reads back").as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect(),
                    _ => continue,
                };
                scan(target.name, &texels, extent[0]);
            }
            // `BABOON_LEVEL_INSPECT=<bsp>:<instance>`: that instance's
            // lightmap record and its lighting data's non-finite values.
            if let Ok(spec) = std::env::var("BABOON_LEVEL_INSPECT") {
                let (b, i) = spec.split_once(':').expect("BABOON_LEVEL_INSPECT=<bsp>:<instance>");
                let (b, i): (u8, usize) = (b.trim().parse().expect("a BSP"), i.trim().parse().expect("an instance"));
                let bsp = loaded.level.bsps.iter().find(|x| x.index == b).expect("the BSP");
                let lightmap = bsp.lightmap.as_ref().expect("a lightmap");
                let record = lightmap.instances.get(i);
                println!("inspect {b}:{i}: record {record:?}");
                if let Some(block) = record.and_then(|r| r.pervertex_block).and_then(|k| lightmap.per_vertex.get(usize::from(k))) {
                    let values: Vec<f32> = block.halves.iter().map(|&h| half_to_f32(h)).collect();
                    let bad = values.iter().filter(|v| !v.is_finite()).count();
                    let max = values.iter().filter(|v| v.is_finite()).fold(0f32, |m, v| m.max(v.abs()));
                    println!("  per-vertex block: {} halves, stride {}, {bad} non-finite, largest |v| {max}", values.len(), block.stride);
                }
                if let Some(probe) = record.and_then(|r| r.probe_block).and_then(|k| lightmap.probes.get(usize::from(k))) {
                    println!("  probe {probe:?}");
                }
            }
        }
        // What each missing texture is (the stand-in took its place): the
        // textures the cache could not make, with why.
        let mut failed: Vec<String> = caches.textures.failed.iter().map(|(key, why)| format!("{} #{}: {why}", key.tag, key.image)).collect();
        failed.sort();
        for line in &failed {
            println!("texture failed: {line}");
        }
        // P2-C: `BABOON_LEVEL_COLOUR=<colouring>` draws the level in a
        // structure colouring: `cluster`, `palette:<key>` (`fog`, `weather`,
        // `acoustics`, … `ClusterPaletteKind::key`) or `pvs` (from
        // `BABOON_LEVEL_PVS_FROM=<bsp>:<cluster>`, else the camera's
        // cluster). It redraws the frame, so it stands before the overlay
        // blocks; the
        // structure overlays themselves are kinds (`portals`, `pvs`, …) and
        // draw through P2-A's block.
        if let Ok(spec) = std::env::var("BABOON_LEVEL_COLOUR") {
            use blam_sim::structures::structure_cluster_palettes::ClusterPaletteTable;
            use blam_sim::structures::structures::cluster_at;
            use blam_render::render::render_debug_structure::colouring_for;
            use blam_sim::scenario::scenario_pvs::pvs_set;
            let colour = match spec.trim() {
                "cluster" => DebugColour::Cluster,
                "pvs" => DebugColour::Pvs,
                other => DebugColour::Palette(
                    other
                        .strip_prefix("palette:")
                        .and_then(ClusterPaletteKind::from_key)
                        .unwrap_or_else(|| panic!("BABOON_LEVEL_COLOUR: cluster, pvs or palette:<{}>", ClusterPaletteKind::ALL.map(|k| k.key()).join("|"))),
                ),
            };
            let mut provider = crate::core::source::store::loose_tags(&crate::core::test_kits::kit_tags(game), game, &crate::core::bundled::locate_definitions_root());
            let table = ClusterPaletteTable::read(&loaded.level, Some(&mut provider as &blam_sim::tag_files::BackendTags));
            for note in &table.notes {
                println!("palette table: {note}");
            }
            let pvs_from = std::env::var("BABOON_LEVEL_PVS_FROM")
                .ok()
                .map(|s| {
                    let (b, c) = s.split_once(':').expect("BABOON_LEVEL_PVS_FROM=<bsp>:<cluster>");
                    ClusterReference { bsp: b.trim().parse().expect("a BSP index"), cluster: c.trim().parse().expect("a cluster index") }
                })
                .or_else(|| cluster_at(&loaded.level, [camera.position.x, camera.position.y, camera.position.z]));
            match colour {
                DebugColour::Palette(kind) => {
                    let counts = table.counts(kind);
                    println!("colour by {}: entries {:?}, {} unpainted", kind.label(), counts.entries, counts.unpainted);
                }
                DebugColour::Pvs => println!("colour by PVS from {pvs_from:?}: {:?} clusters", pvs_from.and_then(|c| pvs_set(&loaded.level, c)).map(|s| s.len())),
                _ => {}
            }
            let recoloured = colouring_for(&loaded.level, &timed, colour, &table, pvs_from);
            if colour.remaps_clusters() && recoloured.is_none() {
                println!("colour {spec}: nothing to remap (no PVS cluster): drawn as cluster colour");
            }
            let scene = recoloured.as_ref().unwrap_or(&timed);
            let frame = layered_frame(&loaded.scene, colour, layers);
            targets = shot_targets(&frame);
            for _ in 0..60 {
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot P2-C colouring") });
                stats = run_frame(gpu, &frame, scene, &visible.visible, &mut caches, &view, &mut encoder, &targets);
                gpu.queue.submit([encoder.finish()]);
                caches.end_frame();
                if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            println!("colouring {spec}: {} draws, {} waiting", stats.draws, stats.draws_waiting);
        }
        // The editor's overlay (P1-C): `BABOON_LEVEL_SELECT=<subject list>`
        // (`SubjectRef::label` / `parse` forms, comma separated: `scenery:0`,
        // `scenery[12]`, `biped@1[0]`; `pick:<n>` names the object of
        // `PickId::object(n)`) boxes the selection; `BABOON_LEVEL_OVERLAYS=
        // <keys>`: `placements` boxes every created placement, `opaque`
        // turns the see-through pass off.
        let select = std::env::var("BABOON_LEVEL_SELECT").ok();
        let overlays = std::env::var("BABOON_LEVEL_OVERLAYS").unwrap_or_default();
        let keys: Vec<&str> = overlays.split(',').map(str::trim).filter(|k| !k.is_empty()).collect();
        for key in &keys {
            // P1-C's words, every overlay kind's key, `all`, and the words
            // other P2 blocks read (`overlay::EXTRA_SHOT_KEYS`), P2-A.
            let known = ["placements", "opaque", "all"].contains(key)
                || crate::app::model_preview::next::overlay::kind(key).is_some()
                || crate::app::model_preview::next::overlay::EXTRA_SHOT_KEYS.contains(key);
            assert!(known, "BABOON_LEVEL_OVERLAYS: unknown key {key:?} (placements, opaque, all, an overlay kind's key, or {:?})", crate::app::model_preview::next::overlay::EXTRA_SHOT_KEYS);
        }
        // P2-D: the lighting and sound kinds (`light_volumes`, `light_gels`,
        // `light_spheres`, `light_projection`, `cubemaps`,
        // `cubemap_reference_points`, `airprobes`, `sh_lighting_points`,
        // `sound_scenery`, `sound_radii`, `acoustic_spaces`,
        // `acoustic_sectors`, `acoustic_transitions`, `atmosphere_dumplings`,
        // `weather_dumplings`) draw from tag reads the app makes in the
        // background: read them here, on this thread, before any block
        // builds the kinds (kept per level id, so `overlay::build` finds
        // them).
        {
            use crate::app::model_preview::next::overlay::OverlayKind;
            use crate::app::model_preview::next::overlay::lights;
            use crate::app::model_preview::next::overlay::sound;
            let wants = |kinds: &[OverlayKind]| keys.contains(&"all") || kinds.iter().any(|kind| keys.contains(&kind.key.0));
            let (want_lights, want_sound) = (wants(lights::KINDS), wants(sound::KINDS));
            if want_lights || want_sound {
                let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
                    tags_root: crate::core::test_kits::kit_tags(game),
                    kit_root: None,
                    game,
                    definitions_root: crate::core::bundled::locate_definitions_root(),
                    scenario: scenario.to_owned(),
                    document: None,
                    selection: None,
                };
                if want_lights {
                    let data = lights::read_now(&loaded, &request);
                    println!("P2-D lighting: {} lights, {} probes, {} skies, warnings {:?}", data.lights.len(), data.probes.len(), data.skies.len(), data.warnings);
                }
                if want_sound {
                    let data = sound::read_now(&loaded, &request);
                    println!("P2-D sound: {} sound scenery, {} acoustic volumes, {} transitions, {} warnings", data.scenery.len(), data.volumes.len(), data.transitions.len(), data.warnings.len());
                }
            }
        }
        if select.is_some() || !keys.is_empty() {
            use blam_render::render::render_picking_placements::PlacementIndex;
            use crate::app::model_preview::next::editor::selection::Selection;
            use crate::app::model_preview::next::editor::selection::project_to_screen;
            use crate::app::model_preview::next::editor::selection_overlay;
            use blam_sim::scenario::scenario_subjects::SubjectRef;
            use blam_render::render::render_instance::PickId;
            use blam_render::render::render_debug::OverlayRenderer;
            let index = PlacementIndex::build(&loaded.level, &loaded.scene);
            println!("placement index: {} created placements", index.len());
            let mut selection = Selection::new();
            for spec in select.as_deref().unwrap_or("").split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let subject = match spec.strip_prefix("pick:") {
                    Some(n) => index.subject_of_pick(PickId::object(n.trim().parse().expect("pick:<object index>"))).unwrap_or_else(|| panic!("{spec}: names no placement")),
                    None => SubjectRef::parse(spec).unwrap_or_else(|e| panic!("BABOON_LEVEL_SELECT: {e}")),
                };
                let world = index.world_box(&loaded.scene.scene, &subject);
                let placement = index.placement_of(&subject).and_then(|p| loaded.level.scenario.placements.get(p as usize));
                let corner = world.and_then(|b| project_to_screen(&view, b.max));
                println!(
                    "selected {}: definition {:?}, position {:?}, box {world:?}, box max corner on screen (y down) {corner:?}, {} instances",
                    subject.label(),
                    placement.and_then(|p| p.definition.as_ref()).map(|d| d.path.as_str()),
                    index.position_of(&subject),
                    index.instances_of(&subject).len()
                );
                assert!(world.is_some(), "{spec}: not a created placement of this level");
                selection.add(subject);
            }
            let mut input = selection_overlay(&index, &loaded.scene.scene, &selection, None, &[], keys.contains(&"placements"));
            input.see_through = !keys.contains(&"opaque");
            println!("overlay: {} lines", input.lines.len());
            let renderer = OverlayRenderer::new(gpu, targets.depth.format);
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot overlay") });
            renderer.draw(gpu, &mut encoder, &targets, &view, &input);
            gpu.queue.submit([encoder.finish()]);
        }
        // P2-E's overlays that need more than P2-A's block gives a kind
        // (which builds every named key, P2-E's `bounding_spheres`,
        // `marker_handles`, `object_names` and `only_selected` included):
        // `collision_models` and `physics_models` read the debug models now;
        // `grid` stands at `BABOON_LEVEL_GRID=x,y,z[,spacing]` (else where
        // the view's centre ray hits the level); `ruler` measures
        // `BABOON_LEVEL_RULER=ax,ay,az,bx,by,bz` and prints the length.
        // `all` takes the first three, and the ruler when its points are set;
        // `opaque` turns the see-through pass off here too.
        const P2E_KEYS: [&str; 4] = ["collision_models", "physics_models", "grid", "ruler"];
        let all = keys.contains(&"all");
        let p2e = |key: &str| keys.contains(&key) || (all && (key != "ruler" || std::env::var("BABOON_LEVEL_RULER").is_ok()));
        if P2E_KEYS.into_iter().any(p2e) {
            use blam_render::render::render_picking_placements::PlacementIndex;
            use blam_sim::scenario::scenario_subjects::SubjectRef;
            use blam_render::render::render_debug_commands::OverlayOut;
            use crate::app::model_preview::next::overlay::grid;
            use crate::app::model_preview::next::overlay::objects::{KitRoots, read_debug_models};
            use blam_render::render::old_render_debug::{ModelPart, ObjectScope, distinct_definitions, model_lines};
            use crate::app::model_preview::next::overlay::ruler;
            use blam_render::render::render_debug::OverlayInput;
            use blam_render::render::render_debug::OverlayRenderer;
            let numbers = |var: &str| -> Option<Vec<f32>> { std::env::var(var).ok().map(|s| s.split(',').map(|n| n.trim().parse().unwrap_or_else(|_| panic!("{var}: numbers"))).collect()) };
            let mut out = OverlayOut::default();
            let parts: Vec<ModelPart> = [("collision_models", ModelPart::Collision), ("physics_models", ModelPart::Physics)]
                .into_iter()
                .filter(|(key, _)| p2e(key))
                .map(|(_, part)| part)
                .collect();
            if !parts.is_empty() {
                let roots = KitRoots { tags_root: crate::core::test_kits::kit_tags(game), definitions_root: crate::core::bundled::locate_definitions_root(), game };
                let models = read_debug_models(&roots, &distinct_definitions(&loaded.level.scenario.placements));
                println!("debug models: {} definitions read, {} notes", models.len(), models.notes.len());
                for note in &models.notes {
                    println!("  {note}");
                }
                let index = PlacementIndex::build(&loaded.level, &loaded.scene);
                let selected = |_: &SubjectRef| false;
                let hides = |_: &SubjectRef| false;
                let scope = ObjectScope { game, placements: &loaded.level.scenario.placements, index: &index, selected: &selected, only_selected: false, hides: &hides };
                for part in parts {
                    let before = out.lines.len();
                    model_lines(&mut out.lines, &scope, &models, part);
                    println!("{part:?} models: {} lines over {} created placements", out.lines.len() - before, index.len());
                }
            }
            if p2e("grid") {
                let given = numbers("BABOON_LEVEL_GRID");
                let at = match &given {
                    Some(v) => Some([v[0], v[1], v[2]]),
                    None => {
                        let (origin, direction) = camera_ray(&camera, size, [0.0, 0.0]);
                        blam_render::render::render_picking::pick(&loaded.scene, &visible.instance_indices(), origin, direction).map(|hit| hit.point)
                    }
                };
                let spacing = given.as_ref().and_then(|v| v.get(3).copied()).unwrap_or(grid::DEFAULT_SPACING);
                match at {
                    Some(at) => {
                        let lines = grid::grid_lines(at, spacing);
                        println!("grid at {at:?}, spacing {spacing}: {} lines", lines.len());
                        out.lines.extend(&lines);
                    }
                    None => println!("grid: the centre ray hit nothing (set BABOON_LEVEL_GRID)"),
                }
            }
            if p2e("ruler") {
                let v = numbers("BABOON_LEVEL_RULER").expect("BABOON_LEVEL_RULER=ax,ay,az,bx,by,bz");
                let mut state = ruler::RulerState::default();
                state.click(loaded.id, Some([v[0], v[1], v[2]]));
                state.click(loaded.id, Some([v[3], v[4], v[5]]));
                ruler::draw_ruler(&mut out, &state, loaded.id, None);
                println!("ruler length {} (label {:?})", state.length(loaded.id).map_or("–".to_owned(), ruler::length_text), out.labels.last().map(|l| l.text.as_str()));
            }
            let input = OverlayInput { lines: out.lines, see_through: !keys.contains(&"opaque"), ..OverlayInput::default() };
            let renderer = OverlayRenderer::new(gpu, targets.depth.format);
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot P2-E overlay") });
            renderer.draw(gpu, &mut encoder, &targets, &view, &input);
            gpu.queue.submit([encoder.finish()]);
        }
        // P2-A: the overlay kinds (`next::overlay`) named in
        // `BABOON_LEVEL_OVERLAYS` (`player_starts`, `trigger_volumes`,
        // `comments`… any kind's key; `all` = every kind the game has),
        // built through `overlay::build` with every other kind off, drawn
        // through the overlay pass; per-kind line / label / marker counts and
        // the labels the view would place are printed (labels are egui text,
        // not in the PNG). `opaque` turns the see-through pass off.
        {
            use blam_render::render::render_picking_placements::PlacementIndex;
            use crate::app::model_preview::next::editor::selection::Selection;
            use crate::app::model_preview::next::overlay;
            use crate::app::model_preview::next::overlay::OverlayCx;
            use crate::app::model_preview::next::overlay::OverlayKey;
            use crate::app::model_preview::next::overlay::OverlayState;
            use blam_render::render::render_debug::OverlayInput;
            use blam_render::render::render_debug::OverlayRenderer;
            let named: Vec<OverlayKey> = if keys.contains(&"all") {
                overlay::kinds_for(loaded.level.scenario.game).map(|kind| kind.key).collect()
            } else {
                keys.iter().filter_map(|key| overlay::kind(key)).map(|kind| kind.key).collect()
            };
            if !named.is_empty() {
                let index = PlacementIndex::build(&loaded.level, &loaded.scene);
                let ctx = eframe::egui::Context::default();
                let selection = Selection::new();
                let hidden = std::collections::BTreeSet::new();
                let mut state = OverlayState::only(&named);
                state.see_through = !keys.contains(&"opaque");
                println!("subject table: {}", loaded.subjects.as_ref().map_or("not read".to_owned(), |t| format!("{} rows, {} unresolved", t.blocks.len(), t.unresolved.len())));
                // The scenario as a document (P2-B: patrol points, cues,
                // performances, set names and CE labels read it).
                let document = {
                    crate::core::source::store::loose_tags(&crate::core::test_kits::kit_tags(game), game, &crate::core::bundled::locate_definitions_root())
                        .read_tag("scenario", scenario)
                        .ok()
                };
                let cx = OverlayCx {
                    ctx: &ctx,
                    tab_key: "level_shot",
                    game: loaded.level.scenario.game,
                    loaded: &loaded,
                    document: document.as_ref(),
                    index: &index,
                    selection: &selection,
                    hidden_nodes: &hidden,
                    state: &state,
                    view: &view,
                    pointer: None,
                    subjects: None,
                };
                for key in &named {
                    let one = overlay::build_where(&cx, |kind| kind.key == *key);
                    println!("overlay {}: {} lines, {} labels, {} markers", key.0, one.lines.len(), one.labels.len(), one.markers.len());
                }
                let out = overlay::build(&cx);
                let placed = overlay::labels::place_labels(&view, &out.labels);
                println!("overlay labels: {} of {} placed in the view", placed.len(), out.labels.len());
                for label in placed.iter().take(12) {
                    println!("  label {:?} at pixel {:?} ({:.1} wu)", label.label.text, label.pixel, label.distance);
                }
                let input = OverlayInput { lines: out.lines, see_through: state.see_through, ..OverlayInput::default() };
                let renderer = OverlayRenderer::new(gpu, targets.depth.format);
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot P2-A overlay") });
                renderer.draw(gpu, &mut encoder, &targets, &view, &input);
                gpu.queue.submit([encoder.finish()]);
            }
        }
        // Sapien's automatic wireframe with the camera outside the BSP
        // (`overlay::outside_bsp`), as the app draws it; no toggle in
        // Sapien, so on unless `BABOON_LEVEL_OUTSIDE_BSP=0`.
        if std::env::var("BABOON_LEVEL_OUTSIDE_BSP").as_deref() != Ok("0") {
            use crate::app::model_preview::next::overlay::outside_bsp;
            use blam_render::render::render_debug::OverlayInput;
            use blam_render::render::render_debug::OverlayRenderer;
            let eye = [camera.position.x, camera.position.y, camera.position.z];
            let lost = outside_bsp::camera_lost(&loaded.level, eye);
            println!("outside BSP: camera {}", if lost { "lost (no cluster): wireframe drawn" } else { "in the level" });
            if lost {
                let bounds = outside_bsp::level_world_bounds(&loaded.level, &loaded.source);
                let out: blam_render::render::render_debug_commands::OverlayOut = outside_bsp::compose(&outside_bsp::geometry_out(&loaded.level), bounds.as_ref());
                println!("outside BSP: {} edges, {} invisible-surface triangles, world bounds {bounds:?}", out.lines.len(), out.lines.triangles.len() / 3);
                let input = OverlayInput { lines: out.lines, see_through: false, ..OverlayInput::default() };
                let renderer = OverlayRenderer::new(gpu, targets.depth.format);
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot outside BSP") });
                renderer.draw(gpu, &mut encoder, &targets, &view, &input);
                gpu.queue.submit([encoder.finish()]);
            }
        }
        let pixels = as_shown(read_back_rgba8(gpu, &targets.ldr));
        let row = size[0] as usize * 4;
        let upright: Vec<u8> = pixels.chunks_exact(row).rev().flatten().copied().collect();
        image::RgbaImage::from_raw(size[0], size[1], upright).expect("a whole picture").save(&out).expect("the PNG saves");
        println!("wrote {out}");
    }
}

/// H2-WHITE: every game's level still at its start camera, as the app shows
/// it, has a sane luminance histogram (neither blown out nor blank).
#[cfg(test)]
mod start_stills {
    use super::*;
    use blam_render::cache::cache_budget::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
    use blam_render::render::render_layer_filter::LevelLayers;
    use blam_render::render::render_layer_filter::layered_frame;
    use blam_render::render::render_layer_filter::visible_level_layered;
    use blam_render::main::main_game::LevelRequest;
    use blam_render::main::main_game::load_level;
    use blam_tags::game::GameId;

    const SIZE: [u32; 2] = [640, 360];

    /// Rec. 601 luma of each pixel of `rgba`, composited over white by its
    /// own alpha (what a viewer that honours alpha shows; opaque pixels are
    /// themselves).
    fn luma_over_white(rgba: &[u8]) -> Vec<u8> {
        rgba.as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                let a = f32::from(p[3]) / 255.0;
                let c = |v: u8| f32::from(v) * a + 255.0 * (1.0 - a);
                (0.299 * c(p[0]) + 0.587 * c(p[1]) + 0.114 * c(p[2])).round() as u8
            })
            .collect()
    }

    /// The histogram's verdict: `Ok(mean)` when under a quarter of the
    /// pixels are saturated (luma ≥ 250), the mean is under 230 and above
    /// 1 (some picture), else why not.
    fn sane(luma: &[u8]) -> Result<f32, String> {
        let mean = luma.iter().map(|&l| f32::from(l)).sum::<f32>() / luma.len() as f32;
        let saturated = luma.iter().filter(|&&l| l >= 250).count() as f32 / luma.len() as f32;
        if saturated >= 0.25 || mean >= 230.0 {
            return Err(format!("saturated: {:.0}% of pixels at luma ≥ 250, mean {mean:.1}", saturated * 100.0));
        }
        if mean <= 1.0 {
            return Err(format!("blank: mean {mean:.2}"));
        }
        Ok(mean)
    }

    /// The level's start still, every layer on (the app's default), read back
    /// raw (the frame's own alpha kept).
    fn start_still(game: GameId, scenario: &str, gpu: &blam_render::rasterizer::rasterizer::Gpu) -> Vec<u8> {
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: crate::core::test_kits::kit_tags(game),
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).unwrap_or_else(|e| panic!("{scenario} loads: {e}"));
        let camera = loaded.start_camera();
        let mut walk = CameraClusterState::default();
        let visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut walk, LevelLayers::ALL_ON);
        advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(0.0));
        let scene = scene_at(&loaded.scene.scene, 0.0);
        let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
        let targets = SceneTargets::for_frame(gpu, SIZE, &frame);
        let expected = match game {
            GameId::Halo3 | GameId::Halo3Odst => Some(wgpu::TextureFormat::Rgba8UnormSrgb),
            GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp if gpu.packed_hdr_targets() => Some(wgpu::TextureFormat::Rg11b10Ufloat),
            GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp => Some(wgpu::TextureFormat::Rgba16Float),
            _ => None,
        };
        if let Some(expected) = expected {
            assert_eq!(frame.hdr_format(gpu), expected, "{scenario}: device-resolved {game:?} HDR preference");
            assert_eq!(targets.hdr.texture.format(), expected, "{scenario}: actual {game:?} HDR attachment");
        }
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        let stats = draw_until_ready(gpu, &frame, &scene, &visible.visible, &mut caches, &camera.view(SIZE), &targets);
        assert_eq!(stats.draws_waiting, 0, "{scenario}: every draw ready");
        read_back_rgba8(gpu, &targets.ldr)
    }

    /// m10's farm buildings from the user's cameras (`size`, the game's field
    /// of view, every layer on but those in `off`), read back raw.
    fn m10_still(gpu: &blam_render::rasterizer::rasterizer::Gpu, loaded: &blam_render::main::main_game::LoadedLevel, at: [f32; 5], off: &str, size: [u32; 2]) -> Vec<u8> {
        let fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloReach), None, size);
        m10_still_at_fov(gpu, loaded, at, off, size, Some(fov_y))
    }

    /// [`m10_still`] at `fov_y`, or with the start camera's field of view
    /// (the level shot's default) where `None`.
    fn m10_still_at_fov(gpu: &blam_render::rasterizer::rasterizer::Gpu, loaded: &blam_render::main::main_game::LoadedLevel, at: [f32; 5], off: &str, size: [u32; 2], fov_y: Option<f32>) -> Vec<u8> {
        let mut camera = loaded.start_camera();
        (camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch) = (at[0], at[1], at[2], at[3], at[4]);
        if let Some(fov_y) = fov_y {
            camera.fov_y = fov_y;
        }
        let layers = if off.is_empty() { LevelLayers::ALL_ON } else { LevelLayers::parse_off(off).expect("layer keys") };
        let mut walk = CameraClusterState::default();
        let visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, size, false, &mut walk, layers);
        advance_level(&loaded.scene, &camera, size, LevelMoment::still(0.0));
        let scene = scene_at(&loaded.scene.scene, 0.0);
        let frame = layered_frame(&loaded.scene, DebugColour::Game, layers);
        let targets = SceneTargets::for_frame(gpu, size, &frame);
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        let stats = draw_until_ready(gpu, &frame, &scene, &visible.visible, &mut caches, &camera.view(size), &targets);
        assert_eq!(stats.draws_waiting, 0, "every draw ready");
        read_back_rgba8(gpu, &targets.ldr)
    }

    /// How many pixels two stills differ in by more than 8 in any channel,
    /// and the box (min x, min y, max x, max y) of those differing by more
    /// than 32.
    fn flare_pixels(on: &[u8], off: &[u8], width: usize) -> (usize, Option<[usize; 4]>) {
        let differ = |(a, b): (&[u8; 4], &[u8; 4])| (0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap_or(0);
        let diffs: Vec<u8> = on.as_chunks::<4>().0.iter().zip(off.as_chunks::<4>().0).map(differ).collect();
        let changed = diffs.iter().filter(|&&d| d > 8).count();
        let bright = diffs.iter().enumerate().filter(|&(_, &d)| d > 32).map(|(k, _)| (k % width, k / width));
        let boxed = bright.fold(None, |b: Option<[usize; 4]>, (x, y)| Some(b.map_or([x, y, x, y], |b| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)])));
        (changed, boxed)
    }

    /// M10-LAMPS: the user's m10 shots showed the farm lamps' lens flares as
    /// white discs ten times the lamps' size (2460 × 1568 from (149.05,
    /// 56.43, 2.63), the lamps under the eave about 30 wu away). The level's
    /// flares drew with none of `lens_flare_evaluate_parameters`' fades and
    /// cone (reach_tag_test 0x14085B000) and at the header's exposure, not
    /// `ILLUM_EXPOSURE`: the lamps' `flare_m10_large_a` is brightest at
    /// `near fade distance` 3 and gone at `far fade distance` 12 (the
    /// `small_a` at 2 and 6), so from that camera the game draws nothing of
    /// them. The flares change 5 pixels there, where the old draw changed
    /// 46,693.
    ///
    /// The control is a camera 2.5 wu in front of lamp 112 (`large_a`,
    /// forward (0.5, 0.865, 0): the light's −up), inside its fades and cone:
    /// the flare draws, and what it brightens by more than 32 stays inside
    /// its quad, `radius` 0.1 scaled by distance, so 0.1 / tan(fov_y / 2) of
    /// the half height on screen (`radius curve` at the light's scale 1.48).
    /// The old draw brightened 173 × 459 px of a 1230 × 784 still there.
    #[test]
    fn m10_farm_lamp_flares_fade_out_with_distance() {
        let scenario = "levels\\solo\\m10\\m10";
        let file = crate::core::test_kits::kit_tags(GameId::HaloReach).join("levels/solo/m10/m10.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("m10_farm_lamp_flares_fade_out_with_distance") else { return };
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: crate::core::test_kits::kit_tags(GameId::HaloReach),
            kit_root: None,
            game: GameId::HaloReach,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("m10 loads");
        let size = [1230, 784];
        let far = [149.05, 56.43, 2.63, 2.424, 0.156];
        let (changed, _) = flare_pixels(&m10_still(gpu, &loaded, far, "", size), &m10_still(gpu, &loaded, far, "flares", size), size[0] as usize);
        println!("from 30 wu: the flares change {changed} px");
        assert!(changed < 100, "the lamps' flares draw past their far fade distance: {changed} px");
        let close = [143.14, 57.46, 1.2, 4.189, 0.0];
        let (changed, bright) = flare_pixels(&m10_still(gpu, &loaded, close, "", size), &m10_still(gpu, &loaded, close, "flares", size), size[0] as usize);
        let fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloReach), None, size);
        let quad = 2.0 * 0.1 / (fov_y * 0.5).tan() * size[1] as f32 * 0.5;
        println!("2.5 wu before lamp 112: the flares change {changed} px, brightening {bright:?} by more than 32; its quad {quad:.0} px across");
        let [x0, y0, x1, y1] = bright.expect("control: the near lamp's flare draws inside its fades and cone");
        assert!(((x1 - x0) as f32) <= quad && ((y1 - y0) as f32) <= quad, "the flare brightens past its quad: {:?}", [x0, y0, x1, y1]);
    }

    /// M10-WILLOW: from (88.92, 76.30, 3.93) the vasewillow foliage drew a
    /// solid near-black triangle (instance 4672 `tree_vasewillow_a_foliage102`,
    /// BSP m10_020 mesh 388 triangle 170): the part drew two-pass, and where a
    /// near card's albedo clipped its static-lighting pass still shaded the
    /// farther card's albedo with the near card's back-face light. The game
    /// draws every `rmfl` structure part single-pass only (the BSP's
    /// postprocess sets `cannot render two pass` from the method's group, X
    /// `0x82FEA690`; `render_structure_reach::cannot_render_two_pass`), so a
    /// card's own alpha clip removes its lighting with it; a RenderDoc capture
    /// of MCC Sapien shows one lit draw per willow instance.
    ///
    /// Measured: in the triangle's box (x 320–559, y 310–455 of 1280 × 720,
    /// the start camera's field of view) 10,004 px read below 24 in every
    /// channel before the fix. Control: more than 10,000 px of the box read
    /// above 40 in some channel (the tree and what is behind it drew).
    #[test]
    fn m10_willow_foliage_draws_single_pass_without_the_black_triangle() {
        let scenario = "levels\\solo\\m10\\m10";
        let file = crate::core::test_kits::kit_tags(GameId::HaloReach).join("levels/solo/m10/m10.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("m10_willow_foliage_draws_single_pass_without_the_black_triangle") else { return };
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: crate::core::test_kits::kit_tags(GameId::HaloReach),
            kit_root: None,
            game: GameId::HaloReach,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("m10 loads");
        // The level shot's default view (`level_shot::SIZE`), where the box was measured.
        let size = [1280, 720];
        let still = m10_still_at_fov(gpu, &loaded, [88.92, 76.30, 3.93, 3.304, -0.184], "", size, None);
        let width = size[0] as usize;
        let black = (310..456).flat_map(|y| (320..560).map(move |x| (x, y))).filter(|&(x, y)| still[(y * width + x) * 4..][..3].iter().all(|&c| c < 24)).count();
        let drawn = (310..456).flat_map(|y| (320..560).map(move |x| (x, y))).filter(|&(x, y)| still[(y * width + x) * 4..][..3].iter().any(|&c| c > 40)).count();
        println!("the willow box: {black} px near black, {drawn} px lit (10,004 near black before)");
        assert!(drawn > 10_000, "control: the box shows the tree and what is behind it: {drawn} px");
        assert!(black < 1_000, "the willow's two-pass black triangle: {black} px near black");
    }

    /// Object lights' flares (`light_submit_lens_flares`' object branch,
    /// reach_tag_test 0x140D61250): dlc_invasion's two warning lights face
    /// each other across a corridor, each a `warning_light` (`Lens Flare`
    /// `flare_large_red`) at its `light` marker. Looking at each lamp from 4
    /// wu in front of it (45 degrees off its forward, 1 wu above), the
    /// flares layer changes pixels at the lamp, at the centre of the still,
    /// and nowhere far from it. Before the object lights' flares were
    /// submitted the layer changed 0 px from both cameras (about 780 and
    /// 600 px after).
    #[test]
    fn dlc_invasion_warning_light_flares_draw_at_their_lamps() {
        let scenario = "levels\\multi\\dlc\\dlc_invasion\\dlc_invasion";
        let file = crate::core::test_kits::kit_tags(GameId::HaloReach).join("levels/multi/dlc/dlc_invasion/dlc_invasion.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("dlc_invasion_warning_light_flares_draw_at_their_lamps") else { return };
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: crate::core::test_kits::kit_tags(GameId::HaloReach),
            kit_root: None,
            game: GameId::HaloReach,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("dlc_invasion loads");
        let size = [1230, 784];
        // Lamp, and the bearing of the camera from it (radians): in front of
        // each (its forward +y and −y), 45 degrees to the side.
        for (lamp, bearing) in [([31.731, -0.789, -6.731], 3.0 * std::f32::consts::FRAC_PI_4), ([31.726, 2.819, -6.738], 5.0 * std::f32::consts::FRAC_PI_4)] {
            let eye: [f32; 3] = [lamp[0] + 4.0 * bearing.cos(), lamp[1] + 4.0 * bearing.sin(), lamp[2] + 1.0];
            let to: [f32; 3] = std::array::from_fn(|k| lamp[k] - eye[k]);
            let at = [eye[0], eye[1], eye[2], to[1].atan2(to[0]), (to[2] / to[0].hypot(to[1])).atan()];
            let (changed, bright) = flare_pixels(&m10_still(gpu, &loaded, at, "", size), &m10_still(gpu, &loaded, at, "flares", size), size[0] as usize);
            println!("lamp {lamp:?} from {eye:?}: the flares change {changed} px, brightening {bright:?} by more than 32");
            assert!(changed > 100, "the lamp's flare draws: {changed} px");
            let [x0, y0, x1, y1] = bright.expect("the flare brightens the lamp");
            let (cx, cy) = (size[0] as usize / 2, size[1] as usize / 2);
            assert!(x0 <= cx && cx <= x1 && y0 <= cy && cy <= y1, "at the lamp, the still's centre: {:?}", [x0, y0, x1, y1]);
            assert!(x1 - x0 < 60 && y1 - y0 < 60, "nowhere far from it: {:?}", [x0, y0, x1, y1]);
        }
    }

    /// Halo 2's 03a and 06a, CE's a30, Halo 3's guardian, Reach's
    /// 30_settlement, Halo 4's z11_valhalla and H2AMP's ca_relic: each start still, as the app
    /// shows it ([`as_shown`]: opaque), is neither saturated nor blank.
    /// Controls: an all-white picture fails the check; and Halo 2's raw still,
    /// its frame alpha kept (0 after its post) and composited over white as
    /// a viewer does, saturates: the "all white" stills H2-FX-AUDIT saw.
    #[test]
    fn level_start_stills_are_not_saturated() {
        assert!(sane(&vec![255u8; 1000]).is_err(), "control: a white picture fails");
        assert!(sane(&vec![0u8; 1000]).is_err(), "control: a black picture fails");
        let Some(gpu) = blam_render::harness::device::gpu_for("level_start_stills_are_not_saturated") else { return };
        let levels = [
            (GameId::Halo2, "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa"),
            (GameId::Halo2, "scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls"),
            (GameId::HaloCe, "levels\\a30\\a30"),
            (GameId::Halo3, "levels\\multi\\guardian\\guardian"),
            (GameId::HaloReach, "levels\\multi\\30_settlement\\30_settlement"),
            (GameId::Halo4, "levels\\multi\\z11_valhalla\\z11_valhalla"),
            (GameId::Halo2Amp, "levels\\sway\\ca_relic\\ca_relic"),
        ];
        let mut failures = Vec::new();
        for (game, scenario) in levels {
            let file = crate::core::test_kits::kit_tags(game).join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("the kit"), &file);
                continue;
            }
            let raw = start_still(game, scenario, gpu);
            let shown = sane(&luma_over_white(&as_shown(raw.clone())));
            let over_white = sane(&luma_over_white(&raw));
            println!("{game:?} {scenario}: as shown {shown:?}; raw alpha over white {over_white:?}");
            if let Err(why) = shown {
                failures.push(format!("{scenario}: {why}"));
            }
            if game == GameId::Halo2 {
                assert!(over_white.is_err(), "control: {scenario}'s raw still over white saturates (its post leaves alpha 0)");
            }
        }
        assert!(failures.is_empty(), "start stills not sane: {failures:#?}");
    }

    /// ca_zanzibar from the user's Sapien camera, (-16.24, -4.85, 6.37), at
    /// the game's field of view, upright as the app shows it.
    fn zanzibar_from_sapiens_camera(gpu: &blam_render::rasterizer::rasterizer::Gpu, loaded: &blam_render::main::main_game::LoadedLevel, yaw: f32, pitch: f32) -> Vec<[f32; 3]> {
        zanzibar_from(gpu, loaded, [-16.24, -4.85, 6.37], yaw, pitch, LevelLayers::ALL_ON, None)
    }

    /// ca_zanzibar from `position`, `yaw` and `pitch` at the game's field of
    /// view with `layers`, upright as the app shows it.
    fn zanzibar_from(gpu: &blam_render::rasterizer::rasterizer::Gpu, loaded: &blam_render::main::main_game::LoadedLevel, position: [f32; 3], yaw: f32, pitch: f32, layers: LevelLayers, omit: Option<(usize, usize)>) -> Vec<[f32; 3]> {
        let mut camera = loaded.start_camera();
        (camera.position.x, camera.position.y, camera.position.z) = (position[0], position[1], position[2]);
        (camera.yaw, camera.pitch) = (yaw, pitch);
        camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::Halo2Amp), None, SIZE);
        let mut walk = CameraClusterState::default();
        let visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut walk, layers);
        advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(0.0));
        let mut scene = scene_at(&loaded.scene.scene, 0.0);
        if let Some((instance, part)) = omit {
            omit_part(&mut scene, instance, part);
        }
        let frame = layered_frame(&loaded.scene, DebugColour::Game, layers);
        let targets = SceneTargets::for_frame(gpu, SIZE, &loaded.scene.frame(DebugColour::Game));
        let expected = if gpu.packed_hdr_targets() { wgpu::TextureFormat::Rg11b10Ufloat } else { wgpu::TextureFormat::Rgba16Float };
        assert_eq!(targets.hdr.texture.format(), expected, "ca_zanzibar's actual HDR attachment");
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        let stats = draw_until_ready(gpu, &frame, &scene, &visible.visible, &mut caches, &camera.view(SIZE), &targets);
        assert_eq!(stats.draws_waiting, 0, "every draw ready");
        assert!(stats.errors.is_empty() && stats.pipelines_failed == 0 && stats.missing_textures == 0, "{stats:?}");
        let raw = read_back_rgba8(gpu, &targets.ldr);
        // The read-back is bottom-up; turn it upright.
        raw.as_chunks::<{ SIZE[0] as usize * 4 }>().0.iter().rev().flat_map(|row| row.as_chunks::<4>().0.iter().map(|p| [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])])).collect()
    }

    /// Mean RGB and luma spread of the rows `rows` (fractions of the height,
    /// top down) of an upright picture from [`zanzibar_from_sapiens_camera`].
    fn band(pixels: &[[f32; 3]], rows: std::ops::Range<f32>) -> ([f32; 3], f32) {
        let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
        let picked: Vec<[f32; 3]> = pixels.chunks_exact(w).enumerate().filter(|(y, _)| rows.contains(&(*y as f32 / h as f32))).flat_map(|(_, row)| row.iter().copied()).collect();
        let n = picked.len() as f32;
        let mean = [0, 1, 2].map(|k| picked.iter().map(|p| p[k]).sum::<f32>() / n);
        let luma = |p: &[f32; 3]| 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
        let m = picked.iter().map(luma).sum::<f32>() / n;
        let spread = (picked.iter().map(|p| (luma(p) - m).powi(2)).sum::<f32>() / n).sqrt();
        (mean, spread)
    }

    /// H2A-SKY: the user's H2A Sapien shots of ca_zanzibar from (-16.24,
    /// -4.85, 6.37) show a blue sky with crisp clouds away from the sun and a
    /// warm glow only around it. Baboon's sky was washed flat grey-orange. The
    /// cause was the fog light at `tint color intensity` (200) × tint; MCC
    /// adds the plain tint (H2AMP Sapien `sub_140C07A80`, blam-sim
    /// `the_fog_light_colour_is_the_tint`). Away from the sun (yaw 312°,
    /// opposite the fog light's 132°) the sky band must read blue and keep
    /// its cloud detail. The control is the view into the sun (yaw 132°,
    /// pitch 20°): the fog light still glows there, so that band is warmer
    /// than the blue one.
    #[test]
    fn ca_zanzibar_sky_reads_blue_away_from_the_sun() {
        let scenario = "levels\\sway\\ca_zanzibar\\ca_zanzibar";
        let file = crate::core::test_kits::kit_tags(GameId::Halo2Amp).join("levels/sway/ca_zanzibar/ca_zanzibar.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("ca_zanzibar_sky_reads_blue_away_from_the_sun") else { return };
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: crate::core::test_kits::kit_tags(GameId::Halo2Amp),
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_zanzibar loads");
        let away = zanzibar_from_sapiens_camera(gpu, &loaded, 312f32.to_radians(), 0.35);
        let toward = zanzibar_from_sapiens_camera(gpu, &loaded, 132f32.to_radians(), 20f32.to_radians());
        let (sky, spread) = band(&away, 0.0..0.35);
        let (sun, _) = band(&toward, 0.3..0.7);
        println!("away from the sun: sky mean {sky:?}, luma spread {spread:.1}; toward it: {sun:?}");
        assert!(sky[2] > sky[0] + 10.0, "the sky away from the sun is not blue: {sky:?}");
        assert!(spread > 4.0, "the sky away from the sun is flat (no cloud detail): spread {spread:.1}");
        assert!(sun[0] - sun[2] > sky[0] - sky[2] + 10.0, "control: the fog light's glow is gone ({sun:?} against {sky:?})");
    }

    /// H2A-DECAL: the user's ca_zanzibar shot (camera (10.32, 14.55, 7.24)
    /// facing +y) showed the "STATION 7" stencil (instance 1657,
    /// `ca_zan_decal_station_01`, `srf_ca_special_blinn_tintable_alphamask_uv2`)
    /// as a solid grey quad; MCC Sapien shows the letters with the wall
    /// between them. Its material's `Transparent Shadow Policy` is `render as
    /// decal (cheap)`: the game draws it in the albedo pass as entry 24
    /// `single_pass_as_decal`, whose vertex shader keeps the second UV in
    /// `texcoord.zw` for the alpha map. Baboon drew it among the sorted
    /// transparents with `single_pass_per_pixel`, whose vertex shader puts
    /// the lightmap UV there, so the mask read one texel everywhere. The
    /// Compare the same frame with only this decal omitted. Hiding all
    /// transparents also removes the sky radiance feeding the shafts, which
    /// changes pixels across the wall that the decal never covered. Check
    /// separately that the layer toggle hides the entire decal.
    #[test]
    fn ca_zanzibar_station_7_draws_its_letters_as_a_decal() {
        use blam_render::render::render_layer_filter::Layer;
        use blam_render::render::render_structure::InstanceOrigin;
        use blam_render::render::views::render_player_view_halo4::{ALBEDO_AS_DECAL, TRANSPARENT};
        use blam_render::render_methods::render_method_submit::VertexKind;
        let scenario = "levels\\sway\\ca_zanzibar\\ca_zanzibar";
        let file = crate::core::test_kits::kit_tags(GameId::Halo2Amp).join("levels/sway/ca_zanzibar/ca_zanzibar.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("ca_zanzibar_station_7_draws_its_letters_as_a_decal") else { return };
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: crate::core::test_kits::kit_tags(GameId::Halo2Amp),
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_zanzibar loads");
        let scene = &loaded.scene.scene;
        let index = loaded.scene.origins.iter().position(|o| matches!(o, InstanceOrigin::Instance { bsp: 0, index: 1657 })).expect("instance 1657 is in the scene");
        let mesh = &scene.meshes[scene.instances[index].mesh.0 as usize].desc;
        let passes = &scene.materials[mesh.parts[0].material.0 as usize].passes;
        assert!(passes.pass(ALBEDO_AS_DECAL, VertexKind::Rigid).is_some(), "the stencil draws as a decal in the albedo");
        assert!(passes.pass(TRANSPARENT, VertexKind::Rigid).is_none(), "and not among the sorted transparents");

        let at = [10.32, 14.55, 7.24];
        let shot = |layers, omit| zanzibar_from(gpu, &loaded, at, std::f32::consts::FRAC_PI_2, 0.0, layers, omit);
        let shown = shot(LevelLayers::ALL_ON, None);
        let without = shot(LevelLayers::ALL_ON, Some((index, 0)));
        let hidden = LevelLayers::ALL_ON.without(Layer::Transparents);
        let hidden_shot = shot(hidden, None);
        let hidden_omitted = shot(hidden, Some((index, 0)));
        assert_eq!(hidden_shot.iter().zip(&hidden_omitted).filter(|(a, b)| a != b).count(), 0, "hidden decal still contributes");
        let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
        // The stencil's rows; the graffiti below starts past 0.75.
        let rows = (h as f32 * 0.3) as usize..(h as f32 * 0.72) as usize;
        let mut changed = Vec::new();
        for y in rows {
            for x in 0..w {
                let (a, b) = (shown[y * w + x], without[y * w + x]);
                if (0..3).map(|k| (a[k] - b[k]).abs()).fold(0.0, f32::max) > 12.0 {
                    changed.push((x, y));
                }
            }
        }
        assert!(changed.len() > 2000, "control: the stencil draws ({} pixels change)", changed.len());
        let (x0, x1) = (changed.iter().map(|p| p.0).min().unwrap(), changed.iter().map(|p| p.0).max().unwrap());
        let (y0, y1) = (changed.iter().map(|p| p.1).min().unwrap(), changed.iter().map(|p| p.1).max().unwrap());
        let fill = changed.len() as f32 / ((x1 - x0 + 1) * (y1 - y0 + 1)) as f32;
        println!("{} pixels change in x {x0}..={x1}, y {y0}..={y1}: fill {fill:.2}", changed.len());
        assert!(fill < 0.5, "the stencil covers its bounds as a quad (fill {fill:.2}), not as letters");
    }

    /// H2A-SHADOWED: ca_zanzibar's blended instances of `render with material
    /// (expensive)` materials (`ca_zan_ground_sand_alpha`, the terrain
    /// tracks, the ruins' dirt skirts, the vines) go to the shadowed
    /// transparents: `c_structure_renderer::render_instance_part` (H2AMP
    /// tag_test `0x140897800`) queues them with `AddShadowedElement`, and
    /// `RenderShadowedTransparents(…, 7)` draws them as pass 20, entries
    /// 31–33 (`single_pass_shadowed_no_fog_*`). The short bridge crate's
    /// `ca_zan_decal_sheet_01` parts (`render as decal (cheap)`) take
    /// `c_object_renderer::add_transparent_mesh_part` (`0x1408F1B90`) to the
    /// as-decal list. None of them answers the sorted transparents' entry.
    #[test]
    fn ca_zanzibar_shadow_policies_leave_the_sorted_transparents() {
        use blam_render::render::render_instance::DrawableTags;
        use blam_render::render::views::render_player_view_halo4::{ALBEDO_AS_DECAL, SHADOWED_TRANSPARENT, TRANSPARENT};
        use blam_render::render_methods::render_method_submit::VertexKind;
        let scenario = "levels\\sway\\ca_zanzibar\\ca_zanzibar";
        let file = crate::core::test_kits::kit_tags(GameId::Halo2Amp).join("levels/sway/ca_zanzibar/ca_zanzibar.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: crate::core::test_kits::kit_tags(GameId::Halo2Amp),
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_zanzibar loads");
        let scene = &loaded.scene.scene;
        let (mut shadowed, mut shadowed_sorted, mut decal_objects, mut decal_objects_sorted) = (0, 0, 0, 0);
        for instance in &scene.instances {
            for part in &scene.meshes[instance.mesh.0 as usize].desc.parts {
                let passes = &scene.materials[part.material.0 as usize].passes;
                if instance.tags.intersects(DrawableTags::INSTANCE) && passes.pass(SHADOWED_TRANSPARENT, VertexKind::Rigid).is_some() {
                    shadowed += 1;
                    shadowed_sorted += usize::from(passes.pass(TRANSPARENT, VertexKind::Rigid).is_some());
                }
                if instance.tags.intersects(DrawableTags::OBJECT) && passes.pass(ALBEDO_AS_DECAL, VertexKind::Skinned).is_some() {
                    decal_objects += 1;
                    decal_objects_sorted += usize::from(passes.pass(TRANSPARENT, VertexKind::Skinned).is_some());
                }
            }
        }
        println!("{shadowed} shadowed instance parts ({shadowed_sorted} also sorted), {decal_objects} as-decal object parts ({decal_objects_sorted} also sorted)");
        assert!(shadowed > 0, "the expensive-policy instances draw among the shadowed transparents");
        assert!(decal_objects > 0, "the short bridge's decal sheet draws as a decal");
        assert_eq!((shadowed_sorted, decal_objects_sorted), (0, 0), "and not among the sorted transparents");
    }
}
