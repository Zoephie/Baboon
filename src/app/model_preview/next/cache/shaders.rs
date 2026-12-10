//! Shader stages by id, and the bind group layouts of the binding
//! convention (`core/shader_interface.rs`). A pipeline worker compiles a
//! stage from its source; nothing here blocks on the GPU. Owned by B-2.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::app::model_preview::next::gpu::pipeline::{ShaderCode, ShaderStageDesc};
use crate::app::model_preview::next::gpu::{Gpu, ShaderId};
use crate::core::shader_interface::{TextureKind, sampler_binding, texture_binding};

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
    full_screen: HashMap<usize, Arc<wgpu::BindGroupLayout>>,
}

impl ShaderCache {
    /// Register `stage`; its id.
    pub fn register(&mut self, stage: ShaderStage) -> ShaderId {
        let id = stage.id();
        self.stages.entry(id).or_insert(stage);
        id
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

    /// The layout of a full-screen stage reading `inputs` colour targets
    /// with `textureLoad`, at bindings 0, 1, ... of group 0.
    pub fn full_screen_layout(&mut self, gpu: &Gpu, inputs: usize) -> Arc<wgpu::BindGroupLayout> {
        self.full_screen
            .entry(inputs)
            .or_insert_with(|| {
                let entries: Vec<wgpu::BindGroupLayoutEntry> = (0..inputs as u32)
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
