//! Halo 2 precomputed radiance transfer: what the `sh prt` layer needs that a
//! tag only holds in raw form. The game turns the render_model's `PRT info`
//! into per-vertex data and per-cluster constants at load; see
//! `prt_project_cluster_basis` and `prt_setup_draw`.

use crate::app::model_preview::data::RenderModelPreview;
use crate::app::model_preview::common::streams::{VertexStream, VertexStreamKind, upload_float_stream};
use crate::app::model_preview::renderer::{PRT_CLUSTER_ATTRIBUTE, PRT_WEIGHTS_ATTRIBUTE};
use std::collections::HashMap;

use blam_tags::{RenderMesh, RenderModel, TagFile, TagStruct};

use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::dx9::binds::Dx9Binds;
use crate::app::model_preview::dx9::passes::{
    DEFAULT_AMBIENT, DEFAULT_DIRECT_COLOR, DEFAULT_INDIRECT_COLOR, DEFAULT_INDIRECT_VECTOR,
    DEFAULT_LIGHTS, Dx9DrawPass, Dx9Light, light_direction,
};
use crate::app::model_preview::dx9::stage::Dx9VertexStage;
use crate::app::model_preview::gl::program::Linked;
use crate::app::model_preview::load::preview_mesh_order;
use eframe::glow::{self, HasContext as _};

/// `info->m_sh_order` is asserted to be 3 in the game.
const SH_ORDER: i128 = 3;
const SH_COEFFICIENTS: usize = 9;
/// Red, green and blue coefficients, for the mean and for each PCA vector.
const CLUSTER_VECTOR: usize = SH_COEFFICIENTS * 3;
/// `pca data offset` counts floats: a cluster id and four weights a vertex.
const VERTEX_FLOATS: usize = 5;
/// The vertex stage takes exactly four PCA vectors, in one `vec4` each.
const PCA_VECTORS: usize = 4;
/// Mean, then red, green and blue weights.
#[cfg(test)]
const CLUSTER_REGISTERS: usize = 4;
/// The size of the vertex stage's constant array: ten clusters on each of the
/// scarab's three LODs, the most in the kit. Beside the bone palette, twice
/// this is more than a driver links.
pub(crate) const H2_PRT_REGISTERS: usize = 120;

/// What a model's `sh prt` passes draw with.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct H2Prt {
    /// Parallel to the preview's vertices: cluster, then four PCA weights.
    /// Clusters count across LODs, which each have their own basis.
    pub(crate) vertices: Vec<[f32; VERTEX_FLOATS]>,
    pub(crate) clusters: Vec<[f32; 4]>,
    pub(crate) light: [f32; 3],
    /// Every LOD's clusters in order, for lighting them again.
    basis: Vec<f32>,
}

impl H2Prt {
    /// Stay parallel to vertices that have none of this.
    pub(crate) fn pad(&mut self, count: usize) {
        self.vertices
            .resize(self.vertices.len() + count, [0.0; VERTEX_FLOATS]);
    }

    /// The constants of every cluster under `lights` and an ambient color.
    pub(crate) fn clusters_lit_by(
        &self,
        lights: &[H2PrtLight],
        ambient: [f32; 3],
    ) -> Vec<[f32; 4]> {
        let mut coefficients = sh_project(lights);
        // A uniform light holds only the first band, at root(4 pi) a unit.
        let band = 2.0 * std::f32::consts::PI.sqrt();
        for (channel, ambient) in coefficients.iter_mut().zip(ambient) {
            channel[0] += ambient * band;
        }
        cluster_constants(&self.basis, &coefficients)
    }

    /// The constants of every cluster under lighting already in SH (F16
    /// H2-MAT, the level's probes): `prt_project_cluster_basis` of the
    /// coefficients as given, nothing added.
    #[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
    pub(crate) fn clusters_from_sh(&self, sh: &[[f32; SH_COEFFICIENTS]; 3]) -> Vec<[f32; 4]> {
        cluster_constants(&self.basis, sh)
    }
}

/// Order-3 SH lighting (red, green, blue) rotated into a model's frame:
/// the coefficients of `d ↦ L(rotation · d)`, `rotation` taking the model's
/// axes to the world's (rows of the 3×3). `prt_build_cluster_constants` (M
/// `0x6CB6E0`) rotates each probe sample by its node's inverse
/// (`sub_63BC40` on `sub_4B9050`'s inverse) before projecting the basis.
/// Each band rotates within itself, so its coefficients are solved from the
/// band's values at fixed directions (least squares over more directions
/// than the band has coefficients: exact for a rotation).
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(crate) fn sh_rotate(sh: &[[f32; SH_COEFFICIENTS]; 3], rotation: [[f32; 3]; 3]) -> [[f32; SH_COEFFICIENTS]; 3] {
    const DIRECTIONS: [[f32; 3]; 12] = [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.6, 0.8, 0.0],
        [0.0, 0.6, 0.8],
        [0.8, 0.0, 0.6],
        [0.48, 0.6, 0.64],
        [-0.48, 0.6, 0.64],
        [0.48, -0.6, 0.64],
        [0.64, 0.48, -0.6],
        [-0.6, -0.64, 0.48],
        [0.36, -0.48, -0.8],
    ];
    let turn = |d: [f32; 3]| -> [f32; 3] { std::array::from_fn(|r| rotation[r][0] * d[0] + rotation[r][1] * d[1] + rotation[r][2] * d[2]) };
    let mut out = *sh;
    for band in [1..4usize, 4..9] {
        let n = band.len();
        // Normal equations: (AᵀA) x = Aᵀ b, per channel, A[k][j] = Y_j(n_k),
        // b[k] = Σ_j c_j Y_j(R n_k).
        let a: Vec<Vec<f64>> = DIRECTIONS.iter().map(|d| sh_evaluate(*d)[band.clone()].iter().map(|v| f64::from(*v)).collect()).collect();
        let turned: Vec<[f32; SH_COEFFICIENTS]> = DIRECTIONS.iter().map(|d| sh_evaluate(turn(*d))).collect();
        for (channel, coefficients) in sh.iter().enumerate() {
            let b: Vec<f64> = turned.iter().map(|y| band.clone().map(|j| f64::from(coefficients[j] * y[j])).sum()).collect();
            let mut m = vec![vec![0.0f64; n + 1]; n];
            for row in 0..n {
                for col in 0..n {
                    m[row][col] = a.iter().map(|r| r[row] * r[col]).sum();
                }
                m[row][n] = a.iter().zip(&b).map(|(r, b)| r[row] * b).sum();
            }
            // Gaussian elimination with partial pivoting.
            for col in 0..n {
                let pivot = (col..n).max_by(|&x, &y| m[x][col].abs().total_cmp(&m[y][col].abs())).unwrap_or(col);
                m.swap(col, pivot);
                let p = m[col][col];
                if p.abs() < 1e-12 {
                    continue;
                }
                for row in 0..n {
                    if row != col {
                        let f = m[row][col] / p;
                        for k in col..=n {
                            m[row][k] -= f * m[col][k];
                        }
                    }
                }
            }
            for (i, j) in band.clone().enumerate() {
                out[channel][j] = if m[i][i].abs() < 1e-12 { 0.0 } else { (m[i][n] / m[i][i]) as f32 };
            }
        }
    }
    out
}

/// One light of what stands in for a level's light probes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct H2PrtLight {
    pub(crate) direction: [f32; 3],
    pub(crate) color: [f32; 3],
}

/// `sh_evaluate_direction`, for order 3.
fn sh_evaluate(direction: [f32; 3]) -> [f32; SH_COEFFICIENTS] {
    let [x, y, z] = direction;
    let inverse_root_pi = 1.0 / std::f32::consts::PI.sqrt();
    let root_3 = 3f32.sqrt() * inverse_root_pi;
    let root_15 = 15f32.sqrt() * inverse_root_pi;
    let root_5 = 5f32.sqrt() * inverse_root_pi;
    [
        inverse_root_pi * 0.5,
        root_3 * y * -0.5,
        root_3 * z * 0.5,
        root_3 * x * -0.5,
        root_15 * y * x * 0.5,
        root_15 * y * z * -0.5,
        root_5 * (z * z * 3.0 - 1.0) * 0.25,
        root_15 * z * x * -0.5,
        root_15 * (x * x - y * y) * 0.25,
    ]
}

/// `sh_project_directional`, for order 3, summed over `lights`.
fn sh_project(lights: &[H2PrtLight]) -> [[f32; SH_COEFFICIENTS]; 3] {
    let mut channels = [[0.0; SH_COEFFICIENTS]; 3];
    for light in lights {
        let shape = sh_evaluate(light.direction);
        for (channel, color) in channels.iter_mut().zip(light.color) {
            for (coefficient, value) in channel.iter_mut().zip(shape) {
                *coefficient += value * color * (std::f32::consts::PI / 1.0625);
            }
        }
    }
    channels
}

fn sh_dot(basis: &[f32], light: &[f32; SH_COEFFICIENTS]) -> f32 {
    basis
        .iter()
        .zip(light)
        .map(|(basis, light)| basis * light)
        .sum()
}

/// `prt_project_cluster_basis`: a cluster's mean, then its red, green and blue
/// PCA weights, one register each.
fn cluster_constants(basis: &[f32], light: &[[f32; SH_COEFFICIENTS]; 3]) -> Vec<[f32; 4]> {
    let cluster_size = CLUSTER_VECTOR * (PCA_VECTORS + 1);
    let channel = |vector: usize, channel: usize| {
        move |cluster: &[f32]| {
            let start = vector * CLUSTER_VECTOR + channel * SH_COEFFICIENTS;
            sh_dot(&cluster[start..start + SH_COEFFICIENTS], &light[channel])
        }
    };
    let mut registers = Vec::new();
    for cluster in basis.chunks_exact(cluster_size) {
        registers.push([
            channel(0, 0)(cluster),
            channel(0, 1)(cluster),
            channel(0, 2)(cluster),
            0.0,
        ]);
        for color in 0..3 {
            registers.push(std::array::from_fn(|vector| {
                channel(vector + 1, color)(cluster)
            }));
        }
    }
    registers
}

fn reals(info: &TagStruct<'_>, block: &str, field: &str) -> Option<Vec<f32>> {
    let block = info.field(block)?.as_block()?;
    block
        .iter()
        .map(|element| element.read_real(field))
        .collect()
}

/// A render model's PRT data, lit by the default lights' two directions.
pub(in crate::app::model_preview) fn read_model_prt(
    tag: &TagFile,
    model: &RenderModel,
    meshes: &[RenderMesh],
) -> Option<H2Prt> {
    read_h2_prt(tag, model, meshes, &h2_prt_lights())
}

/// Read a Halo 2 render_model's PRT data, walking `meshes` in the order the
/// preview appended them. `None` for a model without any, and for one whose
/// data does not fit what the vertex stage takes.
pub(in crate::app) fn read_h2_prt(
    tag: &TagFile,
    model: &RenderModel,
    meshes: &[RenderMesh],
    lights: &[H2PrtLight],
) -> Option<H2Prt> {
    let root = tag.root();
    let info = root.field("PRT info")?.as_block()?;
    let info = info.element(0)?;
    if info.read_int_any("SH Order*")? != SH_ORDER
        || info.read_int_any("pca vectors per cluster*")? != PCA_VECTORS as i128
    {
        return None;
    }
    let cluster_count = usize::try_from(info.read_int_any("num of clusters*")?).ok()?;
    let basis = reals(&info, "cluster basis*", "basis data")?;
    let raw = reals(&info, "raw_pca_data*", "raw pca data")?;
    let light_coefficients = sh_project(lights);
    // The counts and offsets are the tag's, so the sums are checked: a
    // corrupt one makes no PRT rather than a wrapped slice.
    let cluster_floats = cluster_count.checked_mul(CLUSTER_VECTOR * (PCA_VECTORS + 1))?;

    let mut clusters = Vec::new();
    let mut all_basis = Vec::new();
    // Section index to where its data starts and the first cluster of its LOD.
    let mut sections = HashMap::new();
    let lods = info.field("lod info*")?.as_block()?;
    for lod_index in 0..lods.len() {
        let lod = lods.element(lod_index)?;
        let offset = usize::try_from(lod.read_int_any("cluster offset*")?).ok()?;
        let first_cluster = lod_index.checked_mul(cluster_count)?;
        let lod_basis = basis.get(offset..offset.checked_add(cluster_floats)?)?;
        all_basis.extend_from_slice(lod_basis);
        clusters.extend(cluster_constants(lod_basis, &light_coefficients));
        let block = lod.field("section info*")?.as_block()?;
        for index in 0..block.len() {
            let section = block.element(index)?;
            sections.insert(
                usize::try_from(section.read_int_any("section index*")?).ok()?,
                (
                    usize::try_from(section.read_int_any("pca data offset*")?).ok()?,
                    first_cluster,
                ),
            );
        }
    }
    if clusters.len() > H2_PRT_REGISTERS {
        return None;
    }

    let mut vertices = Vec::new();
    for (_, _, mesh_index) in preview_mesh_order(model, meshes.len()) {
        let section = sections.get(&mesh_index);
        for vertex in 0..meshes[mesh_index].vertices.len() {
            let floats = section.and_then(|(offset, first_cluster)| {
                let start = vertex
                    .checked_mul(VERTEX_FLOATS)
                    .and_then(|step| offset.checked_add(step))?;
                let data = raw.get(start..start.checked_add(VERTEX_FLOATS)?)?;
                Some([
                    data[0] + *first_cluster as f32,
                    data[1],
                    data[2],
                    data[3],
                    data[4],
                ])
            });
            vertices.push(floats.unwrap_or_default());
        }
    }
    Some(H2Prt {
        vertices,
        clusters,
        light: lights.first()?.direction,
        basis: all_basis,
    })
}

/// The object path's lighting as a PRT pass takes it: the indirect light,
/// then the direct one from `direction`. The game samples a level's probes
/// here, which a preview stands in for with the same colors the other passes
/// light by. The indirect light alone is what a shadow leaves.
pub(crate) fn h2_prt_object_lights(direction: [f32; 3]) -> ([H2PrtLight; 2], [f32; 3]) {
    let channels = |[r, g, b, _]: [f32; 4]| [r, g, b];
    let [x, y, z, _] = DEFAULT_INDIRECT_VECTOR;
    let lights = [
        H2PrtLight {
            direction: [-x, -y, -z],
            color: channels(DEFAULT_INDIRECT_COLOR),
        },
        H2PrtLight {
            direction,
            color: channels(DEFAULT_DIRECT_COLOR),
        },
    ];
    (lights, channels(DEFAULT_AMBIENT))
}

/// What a model's `sh prt` passes are lit by. The game samples the level's
/// light probes here, and with none it falls back on a stand-in from straight
/// below; a preview uses its own lights instead.
pub(crate) fn h2_prt_lights() -> [H2PrtLight; 2] {
    DEFAULT_LIGHTS.map(|light| H2PrtLight {
        direction: light_direction(&light),
        color: light.color,
    })
}

/// Halo 2's own part of a dx9 pass's uniforms: the PRT clusters and the light
/// they were projected for, where the model has them.
pub(in crate::app::model_preview) struct H2Binds;

impl Dx9Binds for H2Binds {
    /// A Halo 2 decorator's vertex constants.
    unsafe fn bind_own_stage(
        &self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        program: &Linked,
        pass: &Dx9DrawPass,
    ) {
        if matches!(pass.stage, Dx9VertexStage::Decorator(_)) {
            let constants = crate::app::model_preview::decorators::halo_2_vertex_constants(frame);
            // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
            unsafe {
                let location = program.location(gl, "c");
                gl.uniform_4_f32_slice(location.as_ref(), constants.as_flattened());
            }
        }
    }

    /// A Halo 2 decorator's fade, with the Distance card's on
    /// (`SCALE = clamp(3 − distance · k, 0, 1)`, `c53`), and a decorator
    /// model's placement, its own constants.
    unsafe fn bind_own_batch(
        &self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        batch: usize,
        program: &Linked,
        pass: &Dx9DrawPass,
    ) {
        if !matches!(pass.stage, Dx9VertexStage::Decorator(_)) {
            return;
        }
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            if let Some(rate) = frame.preview.h2.decorator_fade.get(&batch)
                && frame.preview.decorators.as_ref().is_some_and(|set| set.layout.fade)
            {
                let location = program.location(gl, "c[53]");
                gl.uniform_4_f32(location.as_ref(), *rate, 3.0, 0.0, 1.0);
            }
            if let Some(rigid) = frame.preview.h2.decorator_rigid.get(&batch) {
                let at = crate::app::model_preview::decorators::HALO_2_RIGID_CONSTANTS;
                let location = program.location(gl, &format!("c[{at}]"));
                gl.uniform_4_f32_slice(location.as_ref(), rigid.as_flattened());
            }
        }
    }

    unsafe fn bind_own_vertex_lighting(
        &self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        program: &Linked,
        light: Option<&Dx9Light>,
    ) {
        let Some(prt) = &frame.preview.h2.prt else {
            return;
        };
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let location = program.location(gl, "u_prt");
            if location.is_some() {
                let clusters = match &frame.h2.prt_clusters {
                    Some([lit, shadowed]) => {
                        if light.is_some() {
                            shadowed
                        } else {
                            lit
                        }
                    }
                    None => &prt.clusters,
                };
                gl.uniform_4_f32_slice(location.as_ref(), clusters.as_flattened());
                let direction = if frame.h2.prt_clusters.is_some() {
                    frame.dx9_object_light()
                } else {
                    prt.light
                };
                let location = program.location(gl, "u_prt_light");
                gl.uniform_3_f32_slice(location.as_ref(), &direction);
            }
        }
    }
}

/// Halo 2's PRT clusters and weights, beside the model's vertices.
pub(in crate::app::model_preview) struct H2PrtStream;

impl VertexStream for H2PrtStream {
    fn kind(&self) -> VertexStreamKind {
        VertexStreamKind::Dx9Prt
    }

    fn present(&self, preview: &RenderModelPreview) -> bool {
        preview.h2.prt.is_some()
    }

    unsafe fn upload(
        &self,
        gl: &glow::Context,
        preview: &RenderModelPreview,
        buffer: glow::NativeBuffer,
    ) {
        let stride = std::mem::size_of::<[f32; 5]>() as i32;
        let attributes = [(PRT_CLUSTER_ATTRIBUTE, 1, 0), (PRT_WEIGHTS_ATTRIBUTE, 4, 4)];
        let vertices = preview.h2.prt.as_ref().map(|prt| prt.vertices.as_slice());
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe { upload_float_stream(gl, buffer, vertices, stride, &attributes) }
    }

    /// Halo 2 lights its PRT clusters model-wide: what is added has none.
    fn pad(&self, preview: &mut RenderModelPreview, count: usize) {
        if let Some(prt) = preview.h2.prt.as_mut() {
            prt.pad(count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F16 H2-MAT: SH lighting rotated into a model's frame is the light
    /// seen from that frame: a directional light along `d` in the world
    /// reads as one along `Rᵀ d` in a model turned by `R`; the control, the
    /// identity, leaves the coefficients as they are.
    #[test]
    fn rotating_sh_lighting_turns_its_light_into_the_model_frame() {
        let light = |direction| H2PrtLight { direction, color: [1.0, 0.5, 0.25] };
        let world = sh_project(&[light([0.6, 0.0, 0.8])]);
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let same = sh_rotate(&world, identity);
        for (a, b) in same.as_flattened().iter().zip(world.as_flattened()) {
            assert!((a - b).abs() < 1e-4, "identity: {a} vs {b}");
        }
        // A 90° yaw (model x along world y) and a tilt about x.
        let (s, c) = (0.3f32.sin(), 0.3f32.cos());
        let yaw = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        let tilt = [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]];
        let mul = |a: [[f32; 3]; 3], b: [[f32; 3]; 3]| -> [[f32; 3]; 3] { std::array::from_fn(|r| std::array::from_fn(|k| (0..3).map(|j| a[r][j] * b[j][k]).sum())) };
        for rotation in [yaw, tilt, mul(yaw, tilt)] {
            let d = [0.6, 0.0, 0.8];
            let local_direction: [f32; 3] = std::array::from_fn(|k| (0..3).map(|r| rotation[r][k] * d[r]).sum());
            let expected = sh_project(&[light(local_direction)]);
            let got = sh_rotate(&world, rotation);
            for (a, b) in got.as_flattened().iter().zip(expected.as_flattened()) {
                assert!((a - b).abs() < 1e-3, "rotated: {a} vs {b}");
            }
        }
        // And the projection of a cluster follows the rotated light.
        let mut basis = vec![0.0; CLUSTER_VECTOR * (PCA_VECTORS + 1)];
        basis[3] = 1.0;
        let prt = H2Prt { basis, ..H2Prt::default() };
        assert!((prt.clusters_from_sh(&world)[0][0] - world[0][3]).abs() < 1e-6);
    }

    #[test]
    fn evaluation_matches_the_constant_band_and_the_signs_the_game_uses() {
        let up = sh_evaluate([0.0, 0.0, 1.0]);
        assert!((up[0] - 0.282_095).abs() < 1e-5);
        assert!((up[2] - 0.488_603).abs() < 1e-5);
        assert_eq!((up[1], up[3]), (0.0, 0.0));
        assert!((up[6] - 0.630_783).abs() < 1e-5);
        let right = sh_evaluate([1.0, 0.0, 0.0]);
        assert!((right[3] + 0.488_603).abs() < 1e-5);
    }

    #[test]
    fn relighting_keeps_what_each_light_adds_apart() {
        let mut basis = vec![0.0; CLUSTER_VECTOR * (PCA_VECTORS + 1)];
        basis[0] = 1.0;
        let prt = H2Prt {
            basis,
            ..H2Prt::default()
        };
        let light = H2PrtLight {
            direction: [0.0, 0.0, 1.0],
            color: [1.0; 3],
        };
        let lit = prt.clusters_lit_by(&[light], [0.0; 3])[0][0];
        let ambient = prt.clusters_lit_by(&[], [0.5; 3])[0][0];
        assert!(lit > 0.0);
        assert!((ambient - std::f32::consts::PI.sqrt()).abs() < 1e-5);
        let both = prt.clusters_lit_by(&[light], [0.5; 3])[0][0];
        assert!((both - lit - ambient).abs() < 1e-5);
    }

    #[test]
    fn a_cluster_holds_its_mean_then_a_weight_register_per_channel() {
        let mut basis = vec![0.0; CLUSTER_VECTOR * (PCA_VECTORS + 1)];
        let light = [[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]; 3];
        // Mean red, green and blue.
        basis[0] = 1.0;
        basis[SH_COEFFICIENTS] = 2.0;
        basis[SH_COEFFICIENTS * 2] = 3.0;
        // Red and blue of the second PCA vector.
        basis[CLUSTER_VECTOR * 2] = 4.0;
        basis[CLUSTER_VECTOR * 2 + SH_COEFFICIENTS * 2] = 5.0;
        let registers = cluster_constants(&basis, &light);
        assert_eq!(registers.len(), CLUSTER_REGISTERS);
        assert_eq!(registers[0], [1.0, 2.0, 3.0, 0.0]);
        assert_eq!(registers[1], [0.0, 4.0, 0.0, 0.0]);
        assert_eq!(registers[2], [0.0; 4]);
        assert_eq!(registers[3], [0.0, 5.0, 0.0, 0.0]);
    }
}
