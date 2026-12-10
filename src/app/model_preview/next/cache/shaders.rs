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

/// Shader stages and layouts.
#[derive(Default)]
pub struct ShaderCache {
    stages: HashMap<ShaderId, ShaderStage>,
    layouts: HashMap<(Vec<TextureKind>, u64, u32), Arc<StandardLayout>>,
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
        let key = (textures.to_vec(), unfilterable, storage);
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
        let texture_entries: Vec<wgpu::BindGroupLayoutEntry> = textures
            .iter()
            .enumerate()
            .flat_map(|(i, kind)| {
                let filterable = i >= 64 || (unfilterable >> i) & 1 == 0;
                let i = i as u32;
                let view_dimension = match kind {
                    TextureKind::D2 => wgpu::TextureViewDimension::D2,
                    TextureKind::D2Array => wgpu::TextureViewDimension::D2Array,
                    TextureKind::Cube => wgpu::TextureViewDimension::Cube,
                    TextureKind::D3 => wgpu::TextureViewDimension::D3,
                };
                [
                    wgpu::BindGroupLayoutEntry {
                        binding: texture_binding(i),
                        visibility,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable },
                            view_dimension,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: sampler_binding(i),
                        visibility,
                        ty: wgpu::BindingType::Sampler(if filterable {
                            wgpu::SamplerBindingType::Filtering
                        } else {
                            wgpu::SamplerBindingType::NonFiltering
                        }),
                        count: None,
                    },
                ]
            })
            .collect();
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
