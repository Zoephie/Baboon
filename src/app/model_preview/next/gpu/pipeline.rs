//! Render pipelines by key, built on worker threads: a cold compile costs
//! about 124 ms, so the UI thread never waits on one. Owned by B-1.
//!
//! Every fixed-function state wgpu bakes into a pipeline is in the key's
//! [`PassState`], packed into small integers so keys hash and compare
//! cheaply. Only the stencil reference and the blend constant stay dynamic
//! (`set_stencil_reference`, `set_blend_constant`); depth bias is pipeline
//! state, an integer in float steps at the fragment's depth (finding 10).
//!
//! Winding is `FrontFace::Cw`: OpenGL's counter-clockwise under the y flip
//! that keeps OpenGL clip space (finding 7), and Direct3D's default front
//! face (clockwise) for stages that write Direct3D clip space.

use std::collections::{HashMap, VecDeque};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use super::device::Gpu;
use super::errors::with_error_scope;
use super::targets::DEPTH_COMPARE;

/// A translated shader stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShaderId(pub u64);

/// A vertex buffer layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VertexLayoutId(pub u32);

/// A set of colour and depth target formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TargetSetId(pub u32);

const BLEND_FACTORS: [wgpu::BlendFactor; 17] = [
    wgpu::BlendFactor::Zero,
    wgpu::BlendFactor::One,
    wgpu::BlendFactor::Src,
    wgpu::BlendFactor::OneMinusSrc,
    wgpu::BlendFactor::SrcAlpha,
    wgpu::BlendFactor::OneMinusSrcAlpha,
    wgpu::BlendFactor::Dst,
    wgpu::BlendFactor::OneMinusDst,
    wgpu::BlendFactor::DstAlpha,
    wgpu::BlendFactor::OneMinusDstAlpha,
    wgpu::BlendFactor::SrcAlphaSaturated,
    wgpu::BlendFactor::Constant,
    wgpu::BlendFactor::OneMinusConstant,
    wgpu::BlendFactor::Src1,
    wgpu::BlendFactor::OneMinusSrc1,
    wgpu::BlendFactor::Src1Alpha,
    wgpu::BlendFactor::OneMinusSrc1Alpha,
];

const BLEND_OPERATIONS: [wgpu::BlendOperation; 5] = [
    wgpu::BlendOperation::Add,
    wgpu::BlendOperation::Subtract,
    wgpu::BlendOperation::ReverseSubtract,
    wgpu::BlendOperation::Min,
    wgpu::BlendOperation::Max,
];

/// Index 0 is `Always` in stencil keys; 1..=8 follow wgpu's discriminants.
const COMPARE_FUNCTIONS: [wgpu::CompareFunction; 9] = [
    wgpu::CompareFunction::Always,
    wgpu::CompareFunction::Never,
    wgpu::CompareFunction::Less,
    wgpu::CompareFunction::Equal,
    wgpu::CompareFunction::LessEqual,
    wgpu::CompareFunction::Greater,
    wgpu::CompareFunction::NotEqual,
    wgpu::CompareFunction::GreaterEqual,
    wgpu::CompareFunction::Always,
];

const STENCIL_OPERATIONS: [wgpu::StencilOperation; 8] = [
    wgpu::StencilOperation::Keep,
    wgpu::StencilOperation::Zero,
    wgpu::StencilOperation::Replace,
    wgpu::StencilOperation::Invert,
    wgpu::StencilOperation::IncrementClamp,
    wgpu::StencilOperation::DecrementClamp,
    wgpu::StencilOperation::IncrementWrap,
    wgpu::StencilOperation::DecrementWrap,
];

fn index_of<T: PartialEq>(table: &[T], value: &T) -> u32 {
    table.iter().position(|entry| entry == value).unwrap_or(0) as u32
}

fn field(bits: u64, shift: u32, width: u32) -> usize {
    ((bits >> shift) & ((1 << width) - 1)) as usize
}

/// A colour target's blend state, packed.
///
/// `0` is no blending (the source replaces the target). Otherwise bit 31 is
/// set and, low bit first: colour source factor (5 bits), colour destination
/// factor (5), colour operation (3), alpha source factor (5), alpha
/// destination factor (5), alpha operation (3). Factors and operations are
/// indices into wgpu's declaration order (`BlendFactor::Zero` = 0 …
/// `OneMinusSrc1Alpha` = 16; `BlendOperation::Add` = 0 … `Max` = 4).
/// wgpu has no constant-alpha factor: OpenGL's `CONSTANT_ALPHA` is
/// `Constant` with a blend constant of (a, a, a, a) (finding 11).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct BlendKey(pub u32);

impl BlendKey {
    /// No blending.
    pub const NONE: Self = Self(0);

    /// `state` packed; `None` is [`Self::NONE`].
    pub fn new(state: Option<wgpu::BlendState>) -> Self {
        let Some(state) = state else { return Self::NONE };
        let component = |c: wgpu::BlendComponent| {
            index_of(&BLEND_FACTORS, &c.src_factor)
                | index_of(&BLEND_FACTORS, &c.dst_factor) << 5
                | index_of(&BLEND_OPERATIONS, &c.operation) << 10
        };
        Self(1 << 31 | component(state.color) | component(state.alpha) << 13)
    }

    /// Source alpha over destination.
    pub fn alpha() -> Self {
        Self::new(Some(wgpu::BlendState::ALPHA_BLENDING))
    }

    /// Source added to destination.
    pub fn additive() -> Self {
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        Self::new(Some(wgpu::BlendState { color: add, alpha: add }))
    }

    /// The blend state, `None` for no blending.
    pub fn state(self) -> Option<wgpu::BlendState> {
        if self.0 & 1 << 31 == 0 {
            return None;
        }
        let bits = u64::from(self.0);
        let component = |shift: u32| wgpu::BlendComponent {
            src_factor: BLEND_FACTORS.get(field(bits, shift, 5)).copied().unwrap_or(wgpu::BlendFactor::One),
            dst_factor: BLEND_FACTORS.get(field(bits, shift + 5, 5)).copied().unwrap_or(wgpu::BlendFactor::Zero),
            operation: BLEND_OPERATIONS.get(field(bits, shift + 10, 3)).copied().unwrap_or(wgpu::BlendOperation::Add),
        };
        Some(wgpu::BlendState { color: component(0), alpha: component(13) })
    }
}

/// A depth compare function, packed.
///
/// `0` is the renderer's reversed-depth test, [`DEPTH_COMPARE`]
/// (`GreaterEqual`), so a default state tests depth. `1..=8` are wgpu's
/// discriminants (`Never` = 1 … `Always` = 8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct CompareKey(pub u8);

impl CompareKey {
    /// `function` packed.
    pub fn new(function: wgpu::CompareFunction) -> Self {
        Self(function as u8)
    }

    /// The compare function.
    pub fn function(self) -> wgpu::CompareFunction {
        match self.0 {
            0 => DEPTH_COMPARE,
            n => COMPARE_FUNCTIONS.get(usize::from(n)).copied().unwrap_or(DEPTH_COMPARE),
        }
    }
}

/// Stencil state, packed.
///
/// `0` is no stencil. Low bit first: front face compare (4 bits; 0 =
/// `Always`, else wgpu's discriminant), fail, depth-fail and pass operations
/// (3 bits each, wgpu's order `Keep` = 0 … `DecrementWrap` = 7); the back
/// face likewise from bit 13; read mask (8 bits) from bit 26 and write mask
/// (8 bits) from bit 34. The reference is dynamic (`set_stencil_reference`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct StencilKey(pub u64);

impl StencilKey {
    /// No stencil.
    pub const NONE: Self = Self(0);

    /// `state` packed. Masks keep their low 8 bits (the stencil is 8-bit).
    pub fn new(state: &wgpu::StencilState) -> Self {
        let face = |f: &wgpu::StencilFaceState| {
            let compare = if f.compare == wgpu::CompareFunction::Always { 0 } else { f.compare as u64 };
            compare
                | u64::from(index_of(&STENCIL_OPERATIONS, &f.fail_op)) << 4
                | u64::from(index_of(&STENCIL_OPERATIONS, &f.depth_fail_op)) << 7
                | u64::from(index_of(&STENCIL_OPERATIONS, &f.pass_op)) << 10
        };
        Self(
            face(&state.front)
                | face(&state.back) << 13
                | u64::from(state.read_mask & 0xff) << 26
                | u64::from(state.write_mask & 0xff) << 34,
        )
    }

    /// The stencil state.
    pub fn state(self) -> wgpu::StencilState {
        let bits = self.0;
        let face = |shift: u32| wgpu::StencilFaceState {
            compare: COMPARE_FUNCTIONS.get(field(bits, shift, 4)).copied().unwrap_or(wgpu::CompareFunction::Always),
            fail_op: STENCIL_OPERATIONS[field(bits, shift + 4, 3)],
            depth_fail_op: STENCIL_OPERATIONS[field(bits, shift + 7, 3)],
            pass_op: STENCIL_OPERATIONS[field(bits, shift + 10, 3)],
        };
        wgpu::StencilState {
            front: face(0),
            back: face(13),
            read_mask: field(bits, 26, 8) as u32,
            write_mask: field(bits, 34, 8) as u32,
        }
    }
}

/// Face culling: `0` none, `1` front faces, `2` back faces.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct CullKey(pub u8);

impl CullKey {
    pub const NONE: Self = Self(0);
    pub const FRONT: Self = Self(1);
    pub const BACK: Self = Self(2);

    /// The face culled.
    pub fn face(self) -> Option<wgpu::Face> {
        match self.0 {
            1 => Some(wgpu::Face::Front),
            2 => Some(wgpu::Face::Back),
            _ => None,
        }
    }
}

/// Depth bias, packed: the constant (`i32`) in the low 32 bits, the slope
/// scale's `f32` bits in the high 32. The clamp is 0 (none).
///
/// Under reversed depth a bias that pulls a decal toward the camera is
/// positive (stored depth grows toward the eye); one constant step is one
/// float step at the fragment's depth (finding 10).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct DepthBiasKey(pub u64);

impl DepthBiasKey {
    /// No bias.
    pub const NONE: Self = Self(0);

    /// `constant` and `slope_scale` packed.
    pub fn new(constant: i32, slope_scale: f32) -> Self {
        Self(u64::from(constant as u32) | u64::from(slope_scale.to_bits()) << 32)
    }

    /// The bias state.
    pub fn state(self) -> wgpu::DepthBiasState {
        wgpu::DepthBiasState {
            constant: self.0 as u32 as i32,
            slope_scale: f32::from_bits((self.0 >> 32) as u32),
            clamp: 0.0,
        }
    }
}

const TOPOLOGIES: [wgpu::PrimitiveTopology; 5] = [
    wgpu::PrimitiveTopology::TriangleList,
    wgpu::PrimitiveTopology::TriangleStrip,
    wgpu::PrimitiveTopology::LineList,
    wgpu::PrimitiveTopology::LineStrip,
    wgpu::PrimitiveTopology::PointList,
];

/// Fill or line, and the topology, packed: bits 0–1 the polygon mode (`0`
/// fill, `1` line, `2` point), bits 2–4 the topology (`0` triangle list,
/// `1` triangle strip, `2` line list, `3` line strip, `4` point list).
/// Line mode needs `POLYGON_MODE_LINE`; lines are one pixel wide.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PolygonKey(pub u8);

impl PolygonKey {
    /// Filled triangle lists.
    pub const FILL: Self = Self(0);
    /// Triangle lists drawn as lines (wireframe).
    pub const LINE: Self = Self(1);

    /// `mode` and `topology` packed.
    pub fn new(mode: wgpu::PolygonMode, topology: wgpu::PrimitiveTopology) -> Self {
        let mode = match mode {
            wgpu::PolygonMode::Fill => 0,
            wgpu::PolygonMode::Line => 1,
            wgpu::PolygonMode::Point => 2,
        };
        Self(mode | (index_of(&TOPOLOGIES, &topology) as u8) << 2)
    }

    /// The polygon mode.
    pub fn mode(self) -> wgpu::PolygonMode {
        match self.0 & 3 {
            1 => wgpu::PolygonMode::Line,
            2 => wgpu::PolygonMode::Point,
            _ => wgpu::PolygonMode::Fill,
        }
    }

    /// The topology.
    pub fn topology(self) -> wgpu::PrimitiveTopology {
        TOPOLOGIES.get(usize::from(self.0 >> 2 & 7)).copied().unwrap_or(wgpu::PrimitiveTopology::TriangleList)
    }
}

/// A pass's fixed-function state.
///
/// `write_mask` holds `wgpu::ColorWrites` bits per target: a default state
/// writes **no** colour (for depth-only passes); [`PassState::opaque`] is
/// the state that writes everything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct PassState {
    pub blend: [BlendKey; 4],
    pub depth_write: bool,
    pub depth_compare: CompareKey,
    pub stencil: StencilKey,
    pub cull: CullKey,
    pub bias: DepthBiasKey,
    pub polygon: PolygonKey,
    pub write_mask: [u8; 4],
}

impl PassState {
    /// Opaque: no blend, depth tested (reversed) and written, every channel
    /// of every target written, back faces culled.
    pub fn opaque() -> Self {
        Self {
            depth_write: true,
            cull: CullKey::BACK,
            write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
            ..Self::default()
        }
    }

    /// Depth only: tested and written, no colour.
    pub fn depth_only() -> Self {
        Self { depth_write: true, cull: CullKey::BACK, ..Self::default() }
    }

    /// Blended over what is drawn: `blend` on every target, depth tested
    /// but not written, nothing culled.
    pub fn blended(blend: BlendKey) -> Self {
        Self {
            blend: [blend; 4],
            depth_write: false,
            write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
            ..Self::default()
        }
    }

    /// Target `i`'s colour state in `format` (targets past the fourth take
    /// the fourth's state).
    pub fn color_target(&self, i: usize, format: wgpu::TextureFormat) -> wgpu::ColorTargetState {
        let at = i.min(3);
        // Formats that cannot blend (integer, 32-bit float without the
        // feature) refuse any blend state; drop it rather than fail.
        let blendable = format.sample_type(None, None).is_some_and(|sample| {
            matches!(sample, wgpu::TextureSampleType::Float { filterable: true })
        });
        wgpu::ColorTargetState {
            format,
            blend: if blendable { self.blend[at].state() } else { None },
            write_mask: wgpu::ColorWrites::from_bits_truncate(u32::from(self.write_mask[at])),
        }
    }

    /// The depth and stencil state in `format`.
    pub fn depth_stencil(&self, format: wgpu::TextureFormat) -> wgpu::DepthStencilState {
        let stencil = if format.has_stencil_aspect() { self.stencil.state() } else { wgpu::StencilState::default() };
        wgpu::DepthStencilState {
            format,
            depth_write_enabled: Some(self.depth_write),
            depth_compare: Some(self.depth_compare.function()),
            stencil,
            bias: self.bias.state(),
        }
    }

    /// The primitive state: winding `Cw`, the key's cull, mode and topology.
    pub fn primitive(&self) -> wgpu::PrimitiveState {
        let topology = self.polygon.topology();
        wgpu::PrimitiveState {
            topology,
            strip_index_format: topology.is_strip().then_some(wgpu::IndexFormat::Uint32),
            front_face: wgpu::FrontFace::Cw,
            cull_mode: self.cull.face(),
            unclipped_depth: false,
            polygon_mode: self.polygon.mode(),
            conservative: false,
        }
    }
}

/// Everything a render pipeline is made from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PipelineKey {
    pub vertex: ShaderId,
    pub fragment: Option<ShaderId>,
    pub layout: VertexLayoutId,
    pub targets: TargetSetId,
    pub state: PassState,
}

/// A shader stage's code.
pub enum ShaderCode {
    /// GLSL 450 through naga's GLSL front end (what the HLSL emitter's wgpu
    /// back end writes).
    Glsl { source: String, stage: wgpu::naga::ShaderStage, defines: Vec<(String, String)> },
    /// WGSL.
    Wgsl(String),
    /// A module already made (by the shader cache).
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    Module(Arc<wgpu::ShaderModule>),
}

impl Default for ShaderCode {
    fn default() -> Self {
        Self::Wgsl(String::new())
    }
}

/// One stage: its code and entry point (`main` for GLSL).
#[derive(Default)]
pub struct ShaderStageDesc {
    pub code: ShaderCode,
    pub entry: String,
}

impl ShaderStageDesc {
    /// A GLSL stage, entry `main`.
    pub fn glsl(source: impl Into<String>, stage: wgpu::naga::ShaderStage) -> Self {
        Self { code: ShaderCode::Glsl { source: source.into(), stage, defines: Vec::new() }, entry: "main".to_owned() }
    }

    /// A WGSL stage at `entry`.
    #[cfg(test)]
    pub fn wgsl(source: impl Into<String>, entry: &str) -> Self {
        Self { code: ShaderCode::Wgsl(source.into()), entry: entry.to_owned() }
    }
}

/// A vertex buffer's layout, owned.
#[derive(Debug, Clone)]
pub struct VertexBufferDesc {
    pub stride: u64,
    pub step: wgpu::VertexStepMode,
    pub attributes: Vec<wgpu::VertexAttribute>,
}

/// What a worker builds a pipeline from. The worker takes the fixed-function
/// state from the request's [`PipelineKey`], not from here, so a key always
/// names the state its pipeline has.
#[derive(Default)]
pub struct PipelineDesc {
    pub label: String,
    pub vertex: ShaderStageDesc,
    pub fragment: Option<ShaderStageDesc>,
    pub buffers: Vec<VertexBufferDesc>,
    /// The bind group layouts by group (`None` for a gap). Empty: wgpu
    /// derives the layout from the shaders.
    pub bind_group_layouts: Vec<Option<Arc<wgpu::BindGroupLayout>>>,
    /// Colour targets by location (`None` for a gap).
    pub color_formats: Vec<Option<wgpu::TextureFormat>>,
    pub depth_format: Option<wgpu::TextureFormat>,
    /// Used when the pipeline is made directly ([`create_pipeline`]); the
    /// cache puts the key's state here.
    pub state: PassState,
    /// Samples a pixel; 0 is 1.
    pub sample_count: u32,
}

/// A pipeline's state in the cache.
#[derive(Clone)]
pub enum PipelineState {
    Ready(Arc<wgpu::RenderPipeline>),
    Pending,
    Failed(String),
}

impl std::fmt::Debug for PipelineState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ready(_) => f.write_str("Ready"),
            Self::Pending => f.write_str("Pending"),
            Self::Failed(why) => write!(f, "Failed({why})"),
        }
    }
}

fn make_module(gpu: &Gpu, label: &str, code: &ShaderCode) -> Arc<wgpu::ShaderModule> {
    let source = match code {
        ShaderCode::Module(module) => return module.clone(),
        ShaderCode::Wgsl(source) => wgpu::ShaderSource::Wgsl(source.as_str().into()),
        ShaderCode::Glsl { source, stage, defines } => {
            let defines: Vec<(&str, &str)> = defines.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Glsl { shader: source.as_str().into(), stage: *stage, defines: &defines },
            });
            return Arc::new(module);
        }
    };
    Arc::new(gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source }))
}

/// Make `desc`'s pipeline now, on this thread, in an error scope. Shader
/// translation or pipeline validation failures come back as the message.
pub fn create_pipeline(gpu: &Gpu, desc: &PipelineDesc) -> Result<wgpu::RenderPipeline, String> {
    with_error_scope(gpu, || {
        let vertex = make_module(gpu, &desc.label, &desc.vertex.code);
        let fragment = desc.fragment.as_ref().map(|stage| (make_module(gpu, &desc.label, &stage.code), stage));
        let groups: Vec<Option<&wgpu::BindGroupLayout>> =
            desc.bind_group_layouts.iter().map(|layout| layout.as_deref()).collect();
        let layout = (!groups.is_empty()).then(|| {
            gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(desc.label.as_str()),
                bind_group_layouts: &groups,
                immediate_size: 0,
            })
        });
        let buffers: Vec<Option<wgpu::VertexBufferLayout<'_>>> = desc
            .buffers
            .iter()
            .map(|buffer| {
                Some(wgpu::VertexBufferLayout {
                    array_stride: buffer.stride,
                    step_mode: buffer.step,
                    attributes: &buffer.attributes,
                })
            })
            .collect();
        let targets: Vec<Option<wgpu::ColorTargetState>> = desc
            .color_formats
            .iter()
            .enumerate()
            .map(|(i, format)| format.map(|format| desc.state.color_target(i, format)))
            .collect();
        gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(desc.label.as_str()),
            layout: layout.as_ref(),
            vertex: wgpu::VertexState {
                module: &vertex,
                entry_point: Some(desc.vertex.entry.as_str()),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &buffers,
            },
            primitive: desc.state.primitive(),
            depth_stencil: desc.depth_format.map(|format| desc.state.depth_stencil(format)),
            multisample: wgpu::MultisampleState { count: desc.sample_count.max(1), mask: !0, alpha_to_coverage_enabled: false },
            fragment: fragment.as_ref().map(|(module, stage)| wgpu::FragmentState {
                module,
                entry_point: Some(stage.entry.as_str()),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        })
    })
    .map_err(|error| error.to_string())
}

type Build = Box<dyn FnOnce() -> PipelineDesc + Send>;

/// A pipeline's state and the tabs that drew with it (`ResourceCaches::set_owner`).
struct Entry {
    state: PipelineState,
    owners: crate::app::model_preview::next::cache::budget::Owners,
}

struct Shared {
    states: Mutex<HashMap<PipelineKey, Entry>>,
    /// Signalled whenever a request finishes.
    done: Condvar,
    pending: AtomicUsize,
    /// Called on the worker whenever a request finishes ([`PipelineCache::on_done`]).
    on_done: Mutex<Option<DoneHook>>,
}

/// What a worker calls when a pipeline is built (or failed): the app's asks
/// egui for a repaint, so a view drawn while pipelines build is drawn again
/// as each lands, however long the compiles take.
pub type DoneHook = Arc<dyn Fn() + Send + Sync>;

impl Shared {
    fn states(&self) -> MutexGuard<'_, HashMap<PipelineKey, Entry>> {
        self.states.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The requests waiting for a worker: those asked [`PipelineCache::get_or_request_first`]
/// go before the rest, each queue in the order asked.
#[derive(Default)]
struct Jobs {
    first: VecDeque<(PipelineKey, Build)>,
    rest: VecDeque<(PipelineKey, Build)>,
    closed: bool,
}

#[derive(Default)]
struct Queue {
    jobs: Mutex<Jobs>,
    /// Signalled when a job is queued or the queue closes.
    work: Condvar,
}

impl Queue {
    fn jobs(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The next job, waiting for one; `None` once closed: the cache is
    /// dropped, so each worker ends after its current job and what is still
    /// queued is never built.
    fn next(&self) -> Option<(PipelineKey, Build)> {
        let mut jobs = self.jobs();
        loop {
            if jobs.closed {
                return None;
            }
            if let Some(job) = jobs.first.pop_front().or_else(|| jobs.rest.pop_front()) {
                return Some(job);
            }
            jobs = self.work.wait(jobs).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Pipelines by key, built by worker threads (8 by default) from a queue
/// of requests.
pub struct PipelineCache {
    shared: Arc<Shared>,
    queue: Arc<Queue>,
    workers: Vec<JoinHandle<()>>,
    /// The tab drawing now ([`Self::set_owner`]).
    owner: Option<u64>,
}

impl PipelineCache {
    /// The design's worker count.
    pub const DEFAULT_THREADS: usize = 8;

    pub fn new(gpu: &Gpu, threads: usize) -> Self {
        let shared = Arc::new(Shared { states: Mutex::new(HashMap::new()), done: Condvar::new(), pending: AtomicUsize::new(0), on_done: Mutex::new(None) });
        let queue = Arc::new(Queue::default());
        let workers = (0..threads.max(1))
            .map(|n| {
                let (gpu, shared, queue) = (gpu.clone(), shared.clone(), queue.clone());
                std::thread::Builder::new()
                    .name(format!("pipeline worker {n}"))
                    .spawn(move || worker(&gpu, &shared, &queue))
                    .expect("a pipeline worker thread")
            })
            .collect();
        Self { shared, queue, workers, owner: None }
    }

    /// Note what is requested or found from now on as `owner`'s (a tab's
    /// token; `None`: no tab's, kept).
    pub fn set_owner(&mut self, owner: Option<u64>) {
        self.owner = owner;
    }

    /// Let go of the pipelines only `owner` (a closed tab) drew with: built
    /// or failed ones are dropped, queued ones taken off the queue (never
    /// built), and one a worker is building is dropped when it lands. How
    /// many went.
    pub fn release(&mut self, owner: u64) -> u64 {
        let mut states = self.shared.states();
        let gone: std::collections::HashSet<PipelineKey> =
            states.iter_mut().filter_map(|(key, entry)| entry.owners.release(owner).then(|| key.clone())).collect();
        if gone.is_empty() {
            return 0;
        }
        states.retain(|key, _| !gone.contains(key));
        let unqueued = {
            let mut jobs = self.queue.jobs();
            let before = jobs.first.len() + jobs.rest.len();
            jobs.first.retain(|(key, _)| !gone.contains(key));
            jobs.rest.retain(|(key, _)| !gone.contains(key));
            before - jobs.first.len() - jobs.rest.len()
        };
        self.shared.pending.fetch_sub(unqueued, Ordering::SeqCst);
        drop(states);
        if unqueued > 0 {
            self.shared.done.notify_all();
        }
        gone.len() as u64
    }

    /// Whether `key` is held, noting no use (a test's look).
    #[cfg(test)]
    fn has(&self, key: &PipelineKey) -> bool {
        self.shared.states().contains_key(key)
    }

    /// Requests waiting for a worker, not yet started.
    #[cfg(test)]
    pub fn queued(&self) -> usize {
        let jobs = self.queue.jobs();
        jobs.first.len() + jobs.rest.len()
    }

    /// The pipeline for `key`, or `Pending` while a worker builds it from
    /// `build`. `build` runs on the worker, never here.
    pub fn get_or_request(&self, key: &PipelineKey, build: impl FnOnce() -> PipelineDesc + Send + 'static) -> PipelineState {
        self.request(key, Box::new(build), false)
    }

    /// [`Self::get_or_request`], built before every request not asked this
    /// way (LOAD-PERF B): a frame's full-screen stages (its post chain and
    /// composite), so a view whose materials are still building shows what
    /// is built rather than the clear colour.
    pub fn get_or_request_first(&self, key: &PipelineKey, build: impl FnOnce() -> PipelineDesc + Send + 'static) -> PipelineState {
        self.request(key, Box::new(build), true)
    }

    fn request(&self, key: &PipelineKey, build: Build, first: bool) -> PipelineState {
        let mut states = self.shared.states();
        if let Some(entry) = states.get_mut(key) {
            entry.owners.note(self.owner);
            return entry.state.clone();
        }
        let state = {
            let mut jobs = self.queue.jobs();
            if jobs.closed {
                PipelineState::Failed("the pipeline workers have stopped".to_owned())
            } else {
                if first { &mut jobs.first } else { &mut jobs.rest }.push_back((key.clone(), build));
                self.shared.pending.fetch_add(1, Ordering::SeqCst);
                PipelineState::Pending
            }
        };
        self.queue.work.notify_one();
        let mut owners = crate::app::model_preview::next::cache::budget::Owners::default();
        owners.note(self.owner);
        states.insert(key.clone(), Entry { state: state.clone(), owners });
        state
    }

    /// Call `hook` (on a worker) each time a request finishes.
    pub fn on_done(&self, hook: DoneHook) {
        *self.shared.on_done.lock().unwrap_or_else(PoisonError::into_inner) = Some(hook);
    }

    /// Pipelines requested so far, built, building or failed: what the
    /// cache holds.
    pub fn len(&self) -> usize {
        self.shared.states().len()
    }

    /// Requests not yet built.
    pub fn pending(&self) -> usize {
        self.shared.pending.load(Ordering::SeqCst)
    }

    /// `key`'s state now, without requesting it (noted as the drawing
    /// tab's, as a request is).
    pub fn peek(&self, key: &PipelineKey) -> Option<PipelineState> {
        let mut states = self.shared.states();
        let entry = states.get_mut(key)?;
        entry.owners.note(self.owner);
        Some(entry.state.clone())
    }

    /// Request `key` and wait for its worker. Never on the UI thread: for
    /// tests, snapshots and loading jobs.
    #[cfg(test)]
    pub fn get_blocking(&self, key: &PipelineKey, build: impl FnOnce() -> PipelineDesc + Send + 'static) -> PipelineState {
        let _ = self.get_or_request(key, build);
        let mut states = self.shared.states();
        loop {
            match states.get(key).map(|entry| &entry.state) {
                Some(PipelineState::Pending) => {
                    states = self.shared.done.wait(states).unwrap_or_else(PoisonError::into_inner);
                }
                Some(state) => return state.clone(),
                None => return PipelineState::Failed("the request vanished".to_owned()),
            }
        }
    }

    /// Wait until no request is pending.
    pub fn wait_idle(&self) {
        let mut states = self.shared.states();
        while self.pending() > 0 {
            states = self.shared.done.wait(states).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

fn worker(gpu: &Gpu, shared: &Shared, queue: &Queue) {
    loop {
        let Some((key, build)) = queue.next() else { return };
        let state = match std::panic::catch_unwind(AssertUnwindSafe(build)) {
            Ok(mut desc) => {
                desc.state = key.state.clone();
                match create_pipeline(gpu, &desc) {
                    Ok(pipeline) => PipelineState::Ready(Arc::new(pipeline)),
                    Err(why) => PipelineState::Failed(why),
                }
            }
            Err(_) => PipelineState::Failed("the pipeline's build closure panicked".to_owned()),
        };
        let mut states = shared.states();
        // Gone: its tabs closed while it was built ([`PipelineCache::release`]).
        if let Some(entry) = states.get_mut(&key) {
            entry.state = state;
        }
        shared.pending.fetch_sub(1, Ordering::SeqCst);
        drop(states);
        shared.done.notify_all();
        let hook = shared.on_done.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(hook) = hook {
            hook();
        }
    }
}

impl Drop for PipelineCache {
    fn drop(&mut self) {
        // Closing the queue ends each worker after its current job.
        self.queue.jobs().closed = true;
        self.queue.work.notify_all();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every blend state round-trips through its key, and distinct states
    /// make distinct keys.
    #[test]
    fn blend_keys_round_trip() {
        let mut keys = std::collections::HashSet::new();
        let mut count = 0;
        for (i, &src) in BLEND_FACTORS.iter().enumerate() {
            for &dst in BLEND_FACTORS.iter().skip(i % 3).step_by(3) {
                for &operation in &BLEND_OPERATIONS {
                    let color = wgpu::BlendComponent { src_factor: src, dst_factor: dst, operation };
                    let alpha = wgpu::BlendComponent { src_factor: dst, dst_factor: src, operation: wgpu::BlendOperation::Max };
                    let state = wgpu::BlendState { color, alpha };
                    let key = BlendKey::new(Some(state));
                    assert_eq!(key.state(), Some(state));
                    assert!(keys.insert(key), "{state:?} collides");
                    count += 1;
                }
            }
        }
        assert!(count > 400);
        assert_eq!(BlendKey::NONE.state(), None);
        assert_ne!(BlendKey::alpha(), BlendKey::additive());
    }

    /// Stencil, compare, bias and polygon keys round-trip; their zero values
    /// mean off, the reversed test, no bias and filled triangle lists.
    #[test]
    fn state_keys_round_trip() {
        let face = wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::Equal,
            fail_op: wgpu::StencilOperation::Zero,
            depth_fail_op: wgpu::StencilOperation::DecrementWrap,
            pass_op: wgpu::StencilOperation::Replace,
        };
        let state = wgpu::StencilState { front: face, back: wgpu::StencilFaceState::IGNORE, read_mask: 0x0f, write_mask: 0xf0 };
        assert_eq!(StencilKey::new(&state).state(), state);
        assert_eq!(StencilKey::NONE.state(), wgpu::StencilState::default());
        assert!(!StencilKey::NONE.state().is_enabled());

        for n in 1..=8u8 {
            let function = CompareKey(n).function();
            assert_eq!(CompareKey::new(function), CompareKey(n));
        }
        assert_eq!(CompareKey::default().function(), wgpu::CompareFunction::GreaterEqual);

        let bias = DepthBiasKey::new(-84, 1.5).state();
        assert_eq!((bias.constant, bias.slope_scale, bias.clamp), (-84, 1.5, 0.0));
        assert!(!DepthBiasKey::NONE.state().is_enabled());

        let polygon = PolygonKey::new(wgpu::PolygonMode::Line, wgpu::PrimitiveTopology::TriangleStrip);
        assert_eq!((polygon.mode(), polygon.topology()), (wgpu::PolygonMode::Line, wgpu::PrimitiveTopology::TriangleStrip));
        assert_eq!(PolygonKey::FILL.topology(), wgpu::PrimitiveTopology::TriangleList);
        assert_eq!(PassState::opaque().primitive().strip_index_format, None);
        assert_eq!(PassState { polygon, ..PassState::opaque() }.primitive().strip_index_format, Some(wgpu::IndexFormat::Uint32));
    }

    /// The default state writes no colour; the opaque one writes all of it.
    #[test]
    fn only_the_opaque_state_writes_colour() {
        let format = wgpu::TextureFormat::Rgba16Float;
        assert_eq!(PassState::default().color_target(0, format).write_mask, wgpu::ColorWrites::empty());
        assert_eq!(PassState::opaque().color_target(0, format).write_mask, wgpu::ColorWrites::ALL);
        assert_eq!(PassState::opaque().color_target(7, format).write_mask, wgpu::ColorWrites::ALL);
        // An integer target drops the blend instead of failing validation.
        assert_eq!(PassState::blended(BlendKey::alpha()).color_target(0, wgpu::TextureFormat::R32Uint).blend, None);
        assert!(PassState::blended(BlendKey::alpha()).color_target(0, format).blend.is_some());
    }

    fn test_key(id: u64) -> PipelineKey {
        PipelineKey { vertex: ShaderId(id), fragment: None, layout: VertexLayoutId(id as u32), targets: TargetSetId(id as u32), state: PassState::opaque() }
    }

    /// Releasing a closed tab drops its pipelines, built or not: a queued
    /// request leaves the queue unbuilt, and one a worker is building is
    /// not put back when it lands. Another tab's (the control) and one
    /// requested with no tab stay, and nothing is left pending.
    #[test]
    fn releasing_a_tab_drops_its_pipelines_and_unqueues_its_requests() {
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("releasing_a_tab_drops_its_pipelines_and_unqueues_its_requests") else { return };
        let mut cache = PipelineCache::new(gpu, 1);
        // The one worker is held on tab 1's first request while the rest queue.
        let (release_worker, held) = std::sync::mpsc::channel::<()>();
        let (started, worker_started) = std::sync::mpsc::channel::<()>();
        cache.set_owner(Some(1));
        let _ = cache.get_or_request(&test_key(1), move || {
            let _ = started.send(());
            let _ = held.recv();
            PipelineDesc::default()
        });
        worker_started.recv().expect("the worker takes the first request");
        let _ = cache.get_or_request(&test_key(2), PipelineDesc::default);
        let _ = cache.get_or_request(&test_key(3), PipelineDesc::default);
        cache.set_owner(Some(2));
        let _ = cache.get_or_request(&test_key(3), PipelineDesc::default);
        let _ = cache.get_or_request(&test_key(4), PipelineDesc::default);
        cache.set_owner(None);
        let _ = cache.get_or_request(&test_key(5), PipelineDesc::default);
        assert_eq!((cache.len(), cache.queued(), cache.pending()), (5, 4, 5));
        assert_eq!(cache.release(1), 2, "tab 1's own: the one building and the one queued");
        assert_eq!(cache.queued(), 3, "the shared request stays queued for tab 2");
        assert!(!cache.has(&test_key(2)) && !cache.has(&test_key(1)));
        assert_eq!(cache.pending(), 4, "the one building still counts until it lands");
        release_worker.send(()).expect("the held build");
        cache.wait_idle();
        assert!(!cache.has(&test_key(1)), "landed after its tab closed: not put back");
        assert_eq!(cache.len(), 3);
        assert!(cache.has(&test_key(3)) && cache.has(&test_key(4)) && cache.has(&test_key(5)));
        assert_eq!(cache.release(2), 2);
        assert_eq!(cache.len(), 1, "requested with no tab: kept");
        assert_eq!(cache.pending(), 0);
    }
}
