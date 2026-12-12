//! Shader stages by id, and the bind group layouts of the binding
//! convention (`core/shader_interface.rs`). A pipeline worker compiles a
//! stage from its source; nothing here blocks on the GPU. Owned by B-2.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::app::model_preview::next::gpu::pipeline::{ShaderCode, ShaderStageDesc};
use crate::app::model_preview::next::gpu::{Gpu, PipelineKey, ShaderId};
use crate::core::shader_interface::{TextureKind, sampler_binding, texture_binding};
use super::budget::Owners;

/// A stage's source.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StageSource {
    Wgsl(Arc<str>),
    /// GLSL 450, entry `main` (what the HLSL emitter's wgpu back end writes).
    Glsl { source: Arc<str>, fragment: bool },
}

/// A registered stage.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ShaderStage {
    pub label: &'static str,
    pub source: StageSource,
    pub entry: String,
}

impl ShaderStage {
    /// The stage's id: a stable hash of its source and entry, so the same
    /// stage registered twice is one stage.
    pub fn id(&self) -> ShaderId {
        let mut hasher = std::hash::DefaultHasher::new();
        self.source.hash(&mut hasher);
        self.entry.hash(&mut hasher);
        ShaderId(hasher.finish())
    }

    /// What a pipeline worker compiles.
    pub fn desc(&self) -> ShaderStageDesc {
        match &self.source {
            StageSource::Wgsl(source) => ShaderStageDesc { code: ShaderCode::Wgsl(source.to_string()), entry: self.entry.clone() },
            StageSource::Glsl { source, fragment } => {
                let stage = if *fragment { wgpu::naga::ShaderStage::Fragment } else { wgpu::naga::ShaderStage::Vertex };
                ShaderStageDesc::glsl(source.to_string(), stage)
            }
        }
    }
}

/// The bind group layouts of a pass under the binding convention.
pub struct StandardLayout {
    /// Groups 0 (uniform block, dynamic offset), 1 (textures and
    /// samplers), 2 (storage buffers, when the pass reads any) and 3 (instance records).
    pub groups: [Arc<wgpu::BindGroupLayout>; 4],
}

/// A [`StandardLayout`]'s key: the texture kinds, their sampler slots, the
/// unfilterable mask and the storage buffer count.
type LayoutKey = (Vec<TextureKind>, Vec<u32>, u64, u32);

/// Shader stages and layouts.
#[derive(Default)]
pub struct ShaderCache {
    stages: HashMap<ShaderId, ShaderStage>,
    layouts: HashMap<LayoutKey, Arc<StandardLayout>>,
    full_screen: HashMap<(usize, bool), Arc<wgpu::BindGroupLayout>>,
    /// The pipeline each full-screen stage last drew with
    /// ([`Self::drew_full_screen`]).
    full_screen_drawn: HashMap<FullScreenSlot, Arc<wgpu::RenderPipeline>>,
    /// The tabs that registered or drew with each stage, and each
    /// full-screen slot's last pipeline: what a closed tab lets go of.
    stage_owners: HashMap<ShaderId, Owners>,
    slot_owners: HashMap<FullScreenSlot, Owners>,
    /// The tab drawing now (`ResourceCaches::set_owner`).
    owner: Option<u64>,
    /// The view drawing now (`ResourceCaches::set_view`): a full-screen
    /// slot's last pipeline is that view's own.
    view: Option<u64>,
}

/// A full-screen stage's place, whatever its fragment shader: its name,
/// its pipeline key less the fragment, and how many targets it reads. Two
/// pipelines of one slot draw into the same targets from the same inputs
/// through the same layout, so either can record the stage. A slot is one
/// view's ([`ShaderCache::set_view`]): two views (two games in a split) have
/// stages of one name, and one view's last pipeline drawn into another's
/// stage is another game's shader in its picture.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FullScreenSlot {
    /// The view it was drawn in (set by the cache, not the caller).
    pub view: Option<u64>,
    pub stage: &'static str,
    pub key: PipelineKey,
    pub inputs: usize,
    /// Whether it reads a constants block after its inputs.
    pub constants: bool,
}

impl FullScreenSlot {
    /// `key`'s slot for stage `stage` reading `inputs` targets, and a
    /// constants block when `constants`.
    pub fn new(stage: &'static str, key: &PipelineKey, inputs: usize, constants: bool) -> Self {
        Self { view: None, stage, key: PipelineKey { fragment: None, ..key.clone() }, inputs, constants }
    }
}

impl ShaderCache {
    /// Register `stage`; its id.
    pub fn register(&mut self, stage: ShaderStage) -> ShaderId {
        let id = stage.id();
        self.stages.entry(id).or_insert(stage);
        self.stage_owners.entry(id).or_default().note(self.owner);
        id
    }

    /// Note that the tab drawing now uses stage `id`, registered before
    /// (by it or another tab).
    pub fn note_use(&mut self, id: ShaderId) {
        if let Some(owners) = self.stage_owners.get_mut(&id) {
            owners.note(self.owner);
        }
    }

    /// Note what is registered or drawn from now on as `owner`'s (a tab's
    /// token; `None`: no tab's, kept).
    pub fn set_owner(&mut self, owner: Option<u64>) {
        self.owner = owner;
    }

    /// Note what draws from now on as view `view`'s (`None`: no view's, a
    /// harness or a shot): its full-screen slots are its own.
    pub fn set_view(&mut self, view: Option<u64>) {
        self.view = view;
    }

    /// Let go of the full-screen slots of views `alive` says are gone.
    pub fn retain_views(&mut self, alive: impl Fn(u64) -> bool) {
        let keep = |slot: &FullScreenSlot| slot.view.is_none_or(&alive);
        self.full_screen_drawn.retain(|slot, _| keep(slot));
        self.slot_owners.retain(|slot, _| keep(slot));
    }

    /// Let go of the stages and full-screen pipelines only `owner` (a
    /// closed tab) used; how many stages went. The layouts stay: a handful,
    /// keyed by shape, shared by every pass.
    pub fn release(&mut self, owner: u64) -> u64 {
        let stages: Vec<ShaderId> = self.stage_owners.iter_mut().filter_map(|(id, owners)| owners.release(owner).then_some(*id)).collect();
        for id in &stages {
            self.stages.remove(id);
            self.stage_owners.remove(id);
        }
        let slots: Vec<FullScreenSlot> = self.slot_owners.iter_mut().filter_map(|(slot, owners)| owners.release(owner).then(|| slot.clone())).collect();
        for slot in &slots {
            self.full_screen_drawn.remove(slot);
            self.slot_owners.remove(slot);
        }
        stages.len() as u64
    }

    /// Full-screen slots holding the pipeline they last drew with.
    pub fn full_screen_drawn_len(&self) -> usize {
        self.full_screen_drawn.len()
    }

    pub fn stage(&self, id: ShaderId) -> Option<&ShaderStage> {
        self.stages.get(&id)
    }

    pub fn len(&self) -> usize {
        self.stages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.stages.is_empty()
    }

    /// The layout of a pass sampling `textures`, made on first use.
    pub fn standard_layout(&mut self, gpu: &Gpu, textures: &[TextureKind]) -> Arc<StandardLayout> {
        self.standard_layout_for(gpu, textures, 0)
    }

    /// The layout of a pass sampling `textures`, where texture `i` is bound
    /// unfilterable (`Float { filterable: false }` with a non-filtering
    /// sampler) when bit `i` of `unfilterable` is set: a depth target or a
    /// 32-bit float target sampled as a material texture. Made on first use.
    pub fn standard_layout_for(&mut self, gpu: &Gpu, textures: &[TextureKind], unfilterable: u64) -> Arc<StandardLayout> {
        self.standard_layout_with(gpu, textures, unfilterable, 0)
    }

    /// [`Self::standard_layout_for`] with `storage` read-only storage
    /// buffers in group 2 (bindings 0..storage).
    pub fn standard_layout_with(&mut self, gpu: &Gpu, textures: &[TextureKind], unfilterable: u64, storage: u32) -> Arc<StandardLayout> {
        let identity: Vec<u32> = (0..textures.len() as u32).collect();
        self.standard_layout_slotted(gpu, textures, &identity, unfilterable, storage)
    }

    /// [`Self::standard_layout_with`] where texture `i` is sampled through
    /// sampler slot `slots[i]` (`TextureBinding::sampler_slot`): one sampler
    /// entry a slot, not a texture.
    pub fn standard_layout_slotted(&mut self, gpu: &Gpu, textures: &[TextureKind], slots: &[u32], unfilterable: u64, storage: u32) -> Arc<StandardLayout> {
        let key = (textures.to_vec(), slots.to_vec(), unfilterable, storage);
        if let Some(found) = self.layouts.get(&key) {
            return found.clone();
        }
        let visibility = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
        let make = |label: &str, entries: &[wgpu::BindGroupLayoutEntry]| {
            Arc::new(gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries }))
        };
        let uniforms = make(
            "pass uniforms",
            &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: None,
                },
                count: None,
            }],
        );
        let mut texture_entries: Vec<wgpu::BindGroupLayoutEntry> = textures
            .iter()
            .enumerate()
            .map(|(i, kind)| {
                let filterable = i >= 64 || (unfilterable >> i) & 1 == 0;
                let view_dimension = match kind {
                    TextureKind::D2 => wgpu::TextureViewDimension::D2,
                    TextureKind::D2Array => wgpu::TextureViewDimension::D2Array,
                    TextureKind::Cube => wgpu::TextureViewDimension::Cube,
                    TextureKind::D3 => wgpu::TextureViewDimension::D3,
                };
                wgpu::BindGroupLayoutEntry {
                    binding: texture_binding(i as u32),
                    visibility,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable }, view_dimension, multisampled: false },
                    count: None,
                }
            })
            .collect();
        texture_entries.extend(slot_filtering(slots, unfilterable).into_iter().enumerate().map(|(slot, filtering)| wgpu::BindGroupLayoutEntry {
            binding: sampler_binding(slot as u32),
            visibility,
            ty: wgpu::BindingType::Sampler(if filtering { wgpu::SamplerBindingType::Filtering } else { wgpu::SamplerBindingType::NonFiltering }),
            count: None,
        }));
        let texture_group = make("pass textures", &texture_entries);
        let storage_entries: Vec<wgpu::BindGroupLayoutEntry> = (0..storage)
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            })
            .collect();
        let storage = make("pass storage", &storage_entries);
        let records = make(
            "instance records",
            &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        );
        let layout = Arc::new(StandardLayout { groups: [uniforms, texture_group, storage, records] });
        self.layouts.insert(key, layout.clone());
        layout
    }

    /// Note that the full-screen stage of `slot` drew with `pipeline`.
    pub fn drew_full_screen(&mut self, slot: FullScreenSlot, pipeline: Arc<wgpu::RenderPipeline>) {
        let slot = FullScreenSlot { view: self.view, ..slot };
        self.slot_owners.entry(slot.clone()).or_default().note(self.owner);
        self.full_screen_drawn.insert(slot, pipeline);
    }

    /// The pipeline the full-screen stage of `slot` last drew with: what it
    /// draws with while its own is still being built
    /// (`stages::executor::prepare_full_screen`).
    pub fn last_full_screen(&self, slot: &FullScreenSlot) -> Option<Arc<wgpu::RenderPipeline>> {
        self.full_screen_drawn.get(&FullScreenSlot { view: self.view, ..slot.clone() }).cloned()
    }

    /// The layout of a full-screen stage reading `inputs` colour targets
    /// with `textureLoad`, at bindings 0, 1, ... of group 0.
    pub fn full_screen_layout(&mut self, gpu: &Gpu, inputs: usize) -> Arc<wgpu::BindGroupLayout> {
        self.full_screen_layout_with(gpu, inputs, false)
    }

    /// [`Self::full_screen_layout`], and when `constants` a uniform block
    /// at binding `inputs` (`StageKind::FullScreenWith`).
    pub fn full_screen_layout_with(&mut self, gpu: &Gpu, inputs: usize, constants: bool) -> Arc<wgpu::BindGroupLayout> {
        self.full_screen
            .entry((inputs, constants))
            .or_insert_with(|| {
                let mut entries: Vec<wgpu::BindGroupLayoutEntry> = (0..inputs as u32)
                    .map(|binding| wgpu::BindGroupLayoutEntry {
                        binding,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    })
                    .collect();
                if constants {
                    entries.push(wgpu::BindGroupLayoutEntry {
                        binding: inputs as u32,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                        count: None,
                    });
                }
                Arc::new(gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("full-screen inputs"),
                    entries: &entries,
                }))
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stages_are_identified_by_source_and_entry() {
        let source: Arc<str> = Arc::from("@vertex fn a() -> @builtin(position) vec4<f32> { return vec4<f32>(); }");
        let stage = |entry: &str| ShaderStage { label: "test", source: StageSource::Wgsl(source.clone()), entry: entry.to_owned() };
        let mut cache = ShaderCache::default();
        let a = cache.register(stage("a"));
        assert_eq!(cache.register(stage("a")), a, "registering again is the same stage");
        assert_ne!(cache.register(stage("b")), a, "another entry is another stage");
        assert_eq!(cache.len(), 2);
        let glsl = ShaderStage { label: "test", source: StageSource::Glsl { source: source.clone(), fragment: false }, entry: "a".to_owned() };
        assert_ne!(glsl.id(), a, "the language is part of the source");
        assert_eq!(cache.stage(a).map(|s| s.entry.as_str()), Some("a"));
    }

    /// A closed tab's stages go; one another tab uses stays (the control),
    /// and one registered with no tab (the built-in stages) is kept.
    #[test]
    fn a_closed_tabs_stages_go_and_shared_ones_stay() {
        let source: Arc<str> = Arc::from("@vertex fn a() -> @builtin(position) vec4<f32> { return vec4<f32>(); }");
        let stage = |entry: &str| ShaderStage { label: "test", source: StageSource::Wgsl(source.clone()), entry: entry.to_owned() };
        let mut cache = ShaderCache::default();
        let built_in = cache.register(stage("built_in"));
        cache.set_owner(Some(1));
        let own = cache.register(stage("own"));
        let shared = cache.register(stage("shared"));
        cache.note_use(built_in);
        cache.set_owner(Some(2));
        cache.note_use(shared);
        cache.set_owner(None);
        assert_eq!(cache.release(1), 1);
        assert!(cache.stage(own).is_none(), "only tab 1 used it");
        assert!(cache.stage(shared).is_some(), "tab 2 still uses it");
        assert!(cache.stage(built_in).is_some(), "registered with no tab: kept");
        assert_eq!(cache.release(2), 1);
        assert!(cache.stage(shared).is_none());
        assert_eq!(cache.len(), 1);
    }
}

/// Each sampler slot of a pass whose texture `i` samples through `slots[i]`,
/// 0..=max: whether it filters (no texture through it is unfilterable, bit
/// `i` of `unfilterable`).
pub fn slot_filtering(slots: &[u32], unfilterable: u64) -> Vec<bool> {
    let count = slots.iter().max().map_or(0, |max| *max as usize + 1);
    let mut filtering = vec![true; count];
    for (i, slot) in slots.iter().enumerate() {
        if i < 64 && (unfilterable >> i) & 1 == 1 {
            filtering[*slot as usize] = false;
        }
    }
    filtering
}

#[cfg(test)]
mod slot_tests {
    use super::slot_filtering;
    use crate::core::hlsl::wgpu::assign_sampler_slots;
    use crate::core::shader_interface::MAX_SAMPLERS;

    /// 18 textures over 3 states make 3 sampler entries; the control, a slot
    /// a texture (the old layout), makes 18, past 16. An unfilterable texture
    /// makes its slot non-filtering.
    #[test]
    fn a_pass_of_18_textures_declares_a_sampler_a_slot() {
        let names: Vec<String> = (0..18).map(|i| format!("t{i}")).collect();
        let states: Vec<(&str, u32)> = names.iter().enumerate().map(|(i, n)| (n.as_str(), (i % 3) as u32)).collect();
        let grouped = assign_sampler_slots(&names, &states).unwrap();
        assert_eq!(slot_filtering(&grouped, 0).len(), 3);
        assert!(slot_filtering(&grouped, 0).len() as u32 <= MAX_SAMPLERS);
        let ungrouped: Vec<u32> = (0..18).collect();
        assert_eq!(slot_filtering(&ungrouped, 0).len(), 18);
        assert!(slot_filtering(&ungrouped, 0).len() as u32 > MAX_SAMPLERS);
        assert_eq!(slot_filtering(&grouped, 1 << 4), vec![true, false, true]);
    }
}

#[cfg(test)]
mod view_slot_tests {
    use super::*;
    use crate::app::model_preview::next::gpu::pipeline::PassState;
    use crate::app::model_preview::next::gpu::{TargetSetId, VertexLayoutId};
    use crate::app::model_preview::next::harness::device;

    /// A full-screen stage's last pipeline is its view's: two views (a CE
    /// and a Halo 3 level in a split) with a stage of one name and shape,
    /// one view's pipeline is never what the other draws while its own
    /// builds. The control: within one view the last pipeline is found, and
    /// with no view set (a harness) as before; a gone view's slots go.
    #[test]
    fn a_full_screen_slot_is_its_views_own() {
        let Some(gpu) = device::gpu_for("full-screen slots by view") else { return };
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("slot test"),
            source: wgpu::ShaderSource::Wgsl("@vertex fn vs() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }\n@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }".into()),
        });
        let pipeline = Arc::new(gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("slot test"),
            layout: None,
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba8Unorm, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        }));
        let key = PipelineKey { vertex: ShaderId(1), fragment: Some(ShaderId(2)), layout: VertexLayoutId(0), targets: TargetSetId(0), state: PassState::default() };
        let slot = FullScreenSlot::new("final", &key, 1, false);
        let mut cache = ShaderCache::default();
        cache.set_view(Some(10));
        cache.drew_full_screen(slot.clone(), Arc::clone(&pipeline));
        assert!(cache.last_full_screen(&slot).is_some(), "control: the view finds its own last pipeline");
        cache.set_view(Some(20));
        assert!(cache.last_full_screen(&slot).is_none(), "another view never draws view 10's pipeline");
        cache.set_view(None);
        assert!(cache.last_full_screen(&slot).is_none(), "nor does a harness");
        cache.drew_full_screen(slot.clone(), Arc::clone(&pipeline));
        assert!(cache.last_full_screen(&slot).is_some(), "control: with no view, as before");
        cache.retain_views(|view| view != 10);
        cache.set_view(Some(10));
        assert!(cache.last_full_screen(&slot).is_none(), "a gone view's slots go");
        cache.set_view(None);
        assert!(cache.last_full_screen(&slot).is_some(), "control: the unviewed slot stays");
    }
}
