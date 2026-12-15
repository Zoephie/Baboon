//! Halo 3's shaders for the wgpu renderer (S-2, docs/scenario-preview-build.md
//! section 5): a level's render-method passes and the engine's explicit
//! shaders, translated from the kit's own HLSL with the emitter's wgpu back
//! end and linked so both stages of a pass agree on every binding.
//!
//! What a level needs (4-h3-odst-digest.md section 4): on structure the
//! entries `albedo`, `static_per_pixel`, `static_per_vertex`, `static_sh`
//! and `static_prt_*` on `world` (clusters) and `rigid` (instances)
//! vertices; `water`'s `static_per_vertex`, whose source declares its own
//! vertex (`water_fx`: "ignore the vertex_type, input vertex type defined
//! locally"); decals on `world` and `flat world`; and the explicit
//! `patchy_fog`, `shadow_apply_*`, `shadow_geometry`, decorator and
//! `lens_flare` shaders, each on the vertex type its `//@generate` line
//! names. `stipple` is ODST's (1-odst section 2.2) and is refused here.
//!
//! A pass is translated once per (definition, options, entry, vertex type,
//! sampler states); its stages are kept by [`ShaderId`] (a hash of the
//! linked source), which the renderer's shader cache turns into modules.

use blam_sim::render::render_blend::RenderMethodDefinitionBlend;
use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::render::render_blend::Gen3Blend;
use blam_tags::render_method::RenderMethodDefinition;
use crate::app::model_preview::gen3::shaders::Gen3Sources;
use blam_shade::shader_compiler::shader_define_gen3::base_defines;
use crate::app::model_preview::next::gpu::{PassState, ShaderId, VertexLayoutId};
use crate::app::model_preview::next::scene::{PassRef, VertexKind};
use blam_shade::hlsl::emit::{Backend, LinkedPass, Stage, TranslateOptions, link};
use blam_shade::interface::WgpuInterface;
use crate::core::source::TagSource;

/// A Halo 3 vertex type a render-method pass compiles for: an index into
/// `gen3::shaders::VERTEX_TYPES` (tool's table of `s_<type>_vertex` and
/// `deform_<type>` names, `sub_140C587A0`'s defines).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Halo3Vertex {
    World,
    Rigid,
    Skinned,
    /// Decals on structure: `s_flat_world_vertex`.
    FlatWorld,
    /// Decals on instances: `s_flat_rigid_vertex`.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    FlatRigid,
}

impl Halo3Vertex {
    fn index(self) -> usize {
        match self {
            Self::World => 0,
            Self::Rigid => 1,
            Self::Skinned => 2,
            Self::FlatWorld => 3,
            Self::FlatRigid => 4,
        }
    }
}

impl From<VertexKind> for Halo3Vertex {
    fn from(kind: VertexKind) -> Self {
        match kind {
            VertexKind::World => Self::World,
            VertexKind::Rigid => Self::Rigid,
            VertexKind::Skinned => Self::Skinned,
        }
    }
}

/// The vertex buffer layout a Halo 3 pass reads. The attributes themselves
/// are in the pass's interface, at the fixed locations of
/// `core::hlsl::wgpu` (by semantic), so the renderer builds each layout from
/// a mesh's streams and the interface's attributes.
pub const fn halo3_layout(vertex: Halo3Vertex) -> VertexLayoutId {
    VertexLayoutId(0x0300 + vertex as u32)
}

/// The water vertex: `water_fx`'s PC shading vertex (three source vertices
/// packed in `POSITION0..7`, `TEXCOORD0..2`, `NORMAL0..4`, under
/// `PC_WATER_TESSELLATION`, which the source defines for `pc`).
pub const WATER_LAYOUT: VertexLayoutId = VertexLayoutId(0x0310);
/// `s_tiny_position_vertex`: the shadow apply and shadow geometry boxes.
pub const TINY_POSITION_LAYOUT: VertexLayoutId = VertexLayoutId(0x0311);
/// `s_decorator_vertex`.
pub const DECORATOR_LAYOUT: VertexLayoutId = VertexLayoutId(0x0312);
/// `s_screen_vertex`: lens flares.
pub const SCREEN_LAYOUT: VertexLayoutId = VertexLayoutId(0x0313);
/// `patchy_fog`'s own vertex.
pub const PATCHY_FOG_LAYOUT: VertexLayoutId = VertexLayoutId(0x0314);
/// `water_ripple`'s vertex type (`s_ripple_vertex`, 19): no attributes, the
/// corners come from `SV_VertexID` (`water_ripple_hlsl`'s
/// `s_ripple_vertex_input` under DX11).
pub const RIPPLE_LAYOUT: VertexLayoutId = VertexLayoutId(0x0315);

/// `shadow_apply`'s variants, by the quality the engine picks
/// (2-h3-placed.md section 3: explicit shaders 76–79).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShadowApplyQuality {
    /// One tap (76).
    Point,
    /// A 3×3 block with bilinear edges (77).
    Bilinear,
    /// 2×2 (79).
    Faster,
    /// 4×4, cinematics and screenshots (78).
    Fancy,
}

/// The decorator shaders the kit ships (`shaders\decorator_*`), each a
/// variant of `decorators.hlsl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Halo3Decorator {
    Default,
    NoWind,
    Static,
    Sun,
    Wavy,
    Shaded,
}

/// The `water_ripple` explicit shader's entries the water renderer draws
/// (`water_ripple_hlsl`'s renames; Ares `render_water.cpp`): each names
/// the render-method entry the engine passes to `set_explicit_shaders`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WaterRippleEntry {
    /// `ripple_apply` (`albedo`, MCC `0x180281F78`): the particles into the
    /// height buffer, `DrawInstanced(strip, 4, 8192)` reading the ripple
    /// structured buffer.
    Apply,
    /// `ripple_slope` (`dynamic_light`): the height buffer's slope, one
    /// full-screen strip.
    Slope,
    /// `underwater` (`shadow_apply`, `render_underwater_fog`): the
    /// full-screen fog while the camera is under water.
    Underwater,
}

/// An explicit shader a level draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Halo3Explicit {
    PatchyFog,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    ShadowApply(ShadowApplyQuality),
    #[allow(dead_code)]
    ShadowGeometry,
    Decorator(Halo3Decorator),
    #[allow(dead_code)]
    LensFlare,
    WaterRipple(WaterRippleEntry),
}

impl Halo3Explicit {
    /// Its file under `shaders\`, without `.hlsl`.
    fn file(self) -> &'static str {
        match self {
            Self::PatchyFog => "patchy_fog",
            Self::ShadowApply(ShadowApplyQuality::Point) => "shadow_apply_point",
            Self::ShadowApply(ShadowApplyQuality::Bilinear) => "shadow_apply_bilinear",
            Self::ShadowApply(ShadowApplyQuality::Faster) => "shadow_apply_faster",
            Self::ShadowApply(ShadowApplyQuality::Fancy) => "shadow_apply_fancy",
            Self::ShadowGeometry => "shadow_geometry",
            Self::Decorator(Halo3Decorator::Default) => "decorator_default",
            Self::Decorator(Halo3Decorator::NoWind) => "decorator_no_wind",
            Self::Decorator(Halo3Decorator::Static) => "decorator_static",
            Self::Decorator(Halo3Decorator::Sun) => "decorator_sun",
            Self::Decorator(Halo3Decorator::Wavy) => "decorator_wavy",
            Self::Decorator(Halo3Decorator::Shaded) => "decorator_shaded",
            Self::LensFlare => "lens_flare",
            Self::WaterRipple(_) => "water_ripple",
        }
    }

    /// Its vertex and pixel entry functions: `default_vs`/`default_ps`, or
    /// for `water_ripple` the entry its rename maps the stage to.
    fn entries(self) -> (&'static str, &'static str) {
        match self {
            Self::WaterRipple(WaterRippleEntry::Apply) => ("albedo_vs", "albedo_ps"),
            Self::WaterRipple(WaterRippleEntry::Slope) => ("dynamic_light_vs", "dynamic_light_ps"),
            Self::WaterRipple(WaterRippleEntry::Underwater) => ("shadow_apply_vs", "shadow_apply_ps"),
            _ => ("default_vs", "default_ps"),
        }
    }

    /// The vertex type and deform its `//@generate` line names
    /// (`tiny_position_only`, `decorator`, `screen`, `patchy_fog`), and the
    /// layout that reads it. Types without a deform of their own keep
    /// world's, which their sources never read.
    fn vertex(self) -> (&'static str, &'static str, VertexLayoutId) {
        match self {
            Self::ShadowApply(_) | Self::ShadowGeometry => {
                ("s_tiny_position_vertex", "deform_tiny_position", TINY_POSITION_LAYOUT)
            }
            Self::Decorator(_) => ("s_decorator_vertex", "deform_decorator", DECORATOR_LAYOUT),
            Self::LensFlare => ("s_screen_vertex", "deform_world", SCREEN_LAYOUT),
            Self::PatchyFog => ("s_patchy_fog_vertex", "deform_world", PATCHY_FOG_LAYOUT),
            Self::WaterRipple(_) => ("s_ripple_vertex", "deform_world", RIPPLE_LAYOUT),
        }
    }
}

/// One translated stage, by its [`ShaderId`].
#[derive(Debug, Clone)]
pub struct Halo3Stage {
    pub source: Arc<str>,
    pub stage: Stage,
}

/// What a pass is translated from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum PassKey {
    Method { definition: String, options: Vec<usize>, entry: String, vertex: Halo3Vertex, states: Vec<(String, u32)> },
    Explicit { shader: Halo3Explicit, states: Vec<(String, u32)> },
    Object { file: String, states: Vec<(String, u32)> },
}

/// A kit's Halo 3 passes for the wgpu renderer, translated on first ask.
pub struct Halo3Shaders {
    sources: Gen3Sources,
    stages: HashMap<ShaderId, Halo3Stage>,
    passes: HashMap<PassKey, Result<PassRef, Arc<str>>>,
}

/// FNV-1a over `text`, the stage kind first: a stage's identity.
fn shader_id(text: &str, stage: Stage) -> ShaderId {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let kind = [u8::from(stage == Stage::Pixel)];
    for byte in kind.iter().chain(text.as_bytes()) {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    ShaderId(hash)
}

/// Whether a pass draws `entry` with depth writes: the albedo pass lays
/// depth and the lit passes after it test equal against it
/// (`c_player_view::render`'s order, 1-h3-level.md section 1). The compare
/// function and blend are the frame stage's (`StageDesc::state_override`),
/// whose encodings are B-1's.
fn entry_state(entry: &str) -> PassState {
    PassState { depth_write: entry == "albedo", ..PassState::default() }
}

impl Halo3Shaders {
    pub fn new(source: &TagSource) -> Self {
        Self { sources: Gen3Sources::new(source), stages: HashMap::new(), passes: HashMap::new() }
    }

    /// The render method definition at `path`, read once.
    pub fn definition(&mut self, path: &str) -> Option<Arc<RenderMethodDefinition>> {
        self.sources.definition(path)
    }

    /// A stage a pass names.
    pub fn stage(&self, id: ShaderId) -> Option<&Halo3Stage> {
        self.stages.get(&id)
    }

    /// `definition`'s pass for `entry` on `vertex`, with `options` (the
    /// render method's, one per category). See [`Self::method_pass`].
    #[cfg(test)]
    pub fn halo3_passes(
        &mut self,
        definition: &RenderMethodDefinition,
        options: &[usize],
        entry: &str,
        vertex: VertexKind,
    ) -> Result<PassRef, String> {
        self.method_pass(definition, options, entry, vertex.into(), &[])
    }

    /// `definition`'s pass for `entry` on `vertex`, its textures sharing
    /// sampler slots by `states` (texture name → state id; needed where a
    /// material's textures need more than 16 samplers). A blended method
    /// compiles its own albedo (`sub_140C587A0`'s `maybe_calc_albedo`).
    /// Water ignores `vertex` and reads [`WATER_LAYOUT`].
    /// What [`Self::method_pass`] translates for `definition`'s `entry` on
    /// `vertex` with `states`, for a prewarm (LOAD-PERF F); `None` where it
    /// translates nothing.
    pub(in crate::app::model_preview) fn prewarm_pass(definition: &Arc<RenderMethodDefinition>, options: &[usize], entry: &str, vertex: Halo3Vertex, states: &[(&str, u32)]) -> Option<blam_shade::shader_compiler::shader_prewarm_gen3::PrewarmPass> {
        if entry == "stipple" || !definition.entry_points.iter().any(|known| known == entry) {
            return None;
        }
        let vertex = if definition.name == "water" { Halo3Vertex::World } else { vertex };
        Some(blam_shade::shader_compiler::shader_prewarm_gen3::PrewarmPass {
            definition: Arc::clone(definition),
            options: options.to_vec(),
            entry: entry.to_owned(),
            vertex_type: vertex.index(),
            own_albedo: definition.blend(options) != Gen3Blend::Opaque,
            backend: Backend::Wgpu450,
            states: states.iter().map(|(name, id)| ((*name).to_owned(), *id)).collect(),
        })
    }

    pub fn method_pass(
        &mut self,
        definition: &RenderMethodDefinition,
        options: &[usize],
        entry: &str,
        vertex: Halo3Vertex,
        states: &[(&str, u32)],
    ) -> Result<PassRef, String> {
        if entry == "stipple" {
            return Err("stipple is ODST's fade pre-pass (1-odst section 2.2); Halo 3 has none".to_owned());
        }
        if !definition.entry_points.iter().any(|known| known == entry) {
            return Err(format!("{} has no entry point {entry}", definition.path));
        }
        let water = definition.name == "water";
        let vertex = if water { Halo3Vertex::World } else { vertex };
        let key = PassKey::Method {
            definition: definition.path.clone(),
            options: options.to_vec(),
            entry: entry.to_owned(),
            vertex,
            states: states.iter().map(|(name, id)| ((*name).to_owned(), *id)).collect(),
        };
        if let Some(known) = self.passes.get(&key) {
            return known.clone().map_err(|error| error.to_string());
        }
        let own_albedo = definition.blend(options) != Gen3Blend::Opaque;
        let layout = if water { WATER_LAYOUT } else { halo3_layout(vertex) };
        let made = self
            .sources
            .translate_entry_for(Backend::Wgpu450, states, definition, options, entry, vertex.index(), own_albedo)
            .and_then(|(vertex_stage, pixel_stage)| link(&vertex_stage, &pixel_stage, states))
            .map(|linked| self.keep(linked, layout, entry_state(entry)))
            .map_err(|error| Arc::<str>::from(format!("{} {entry}: {error}", definition.path)));
        self.passes.insert(key, made.clone());
        made.map_err(|error| error.to_string())
    }

    /// An explicit shader's pass, on the vertex type its source generates
    /// for: `default_vs` and `default_ps` of `shaders\<file>.hlsl` (for
    /// `water_ripple`, the entry's renamed pair), under `sub_140C587A0`'s
    /// defines with that vertex type.
    pub fn explicit(&mut self, shader: Halo3Explicit, states: &[(&str, u32)]) -> Result<PassRef, String> {
        let key = PassKey::Explicit { shader, states: states.iter().map(|(name, id)| ((*name).to_owned(), *id)).collect() };
        if let Some(known) = self.passes.get(&key) {
            return known.clone().map_err(|error| error.to_string());
        }
        let (vertex_type, deform, layout) = shader.vertex();
        let main = format!("#include \"{}.hlsl\"\n", shader.file());
        let target = TranslateOptions { backend: Backend::Wgpu450, sampler_states: states, ..TranslateOptions::default() };
        let dialect = self.sources.dialect();
        let mut compile = |stage: Stage, entry: &str| {
            let mut defines = base_defines(dialect, 0, stage);
            for (name, value) in &mut defines {
                match name.as_str() {
                    "vertex_type" => vertex_type.clone_into(value),
                    "deform" => deform.clone_into(value),
                    _ => {}
                }
            }
            self.sources.compile_for(target, &defines, &main, entry, stage)
        };
        let (vertex_entry, pixel_entry) = shader.entries();
        let made = compile(Stage::Vertex, vertex_entry)
            .and_then(|vertex| Ok((vertex, compile(Stage::Pixel, pixel_entry)?)))
            .and_then(|(vertex, pixel)| link(&vertex, &pixel, states))
            .map(|linked| self.keep(linked, layout, PassState::default()))
            .map_err(|error| Arc::<str>::from(format!("{}: {error}", shader.file())));
        self.passes.insert(key, made.clone());
        made.map_err(|error| error.to_string())
    }

    /// An explicit shader an object's parts draw, as the GL preview's
    /// `Gen3Sources::explicit_pass` compiles it: `default_vs` and
    /// `default_ps` of `shaders\<file>.hlsl` on the skinned vertex
    /// (`VERTEX_SKINNED`): the shield impact (`shield_impact`, ODST's
    /// `shield_impact_procedural_uv`).
    pub fn object_explicit(&mut self, file: &str, states: &[(&str, u32)]) -> Result<PassRef, String> {
        let key = PassKey::Object { file: file.to_owned(), states: states.iter().map(|(name, id)| ((*name).to_owned(), *id)).collect() };
        if let Some(known) = self.passes.get(&key) {
            return known.clone().map_err(|error| error.to_string());
        }
        let main = format!("#include \"{file}.hlsl\"\n");
        let target = TranslateOptions { backend: Backend::Wgpu450, sampler_states: states, ..TranslateOptions::default() };
        let dialect = self.sources.dialect();
        let vertex = Halo3Vertex::Skinned;
        let mut compile = |stage: Stage, entry: &str| {
            let defines = base_defines(dialect, vertex.index(), stage);
            self.sources.compile_for(target, &defines, &main, entry, stage)
        };
        let made = compile(Stage::Vertex, "default_vs")
            .and_then(|vertex_stage| Ok((vertex_stage, compile(Stage::Pixel, "default_ps")?)))
            .and_then(|(vertex_stage, pixel_stage)| link(&vertex_stage, &pixel_stage, states))
            .map(|linked| self.keep(linked, halo3_layout(vertex), PassState::default()))
            .map_err(|error| Arc::<str>::from(format!("{file}: {error}")));
        self.passes.insert(key, made.clone());
        made.map_err(|error| error.to_string())
    }

    /// A linked pair's stages kept by id, as a pass.
    fn keep(&mut self, linked: LinkedPass, layout: VertexLayoutId, state: PassState) -> PassRef {
        let LinkedPass { vertex, pixel, interface } = linked;
        let vertex_id = shader_id(&vertex, Stage::Vertex);
        let pixel_id = shader_id(&pixel, Stage::Pixel);
        self.stages.entry(vertex_id).or_insert_with(|| Halo3Stage { source: Arc::from(vertex), stage: Stage::Vertex });
        self.stages.entry(pixel_id).or_insert_with(|| Halo3Stage { source: Arc::from(pixel), stage: Stage::Pixel });
        PassRef {
            vertex: vertex_id,
            fragment: Some(pixel_id),
            layout,
            interface: Some(Arc::<WgpuInterface>::new(interface)),
            state,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
    use crate::app::model_preview::load::TagReader;
    use crate::core::game::GameId;
    use blam_shade::hlsl::naga_check::{block_disagreement, naga_check};
    use blam_tags::render_method::RenderMethod;
    use std::collections::{BTreeMap, BTreeSet};

    /// The structure entries a level's parts select (1-h3-level.md section
    /// 2; 4-h3-odst-digest.md section 4), each tried on every structure
    /// vertex type; a definition without one is skipped.
    const STRUCTURE_ENTRIES: [&str; 7] = [
        "albedo",
        "static_per_pixel",
        "static_per_vertex",
        "static_sh",
        "static_prt_ambient",
        "static_prt_linear",
        "static_prt_quadratic",
    ];

    /// A render method by its tag reference: definition path and options.
    fn method(reader: &TagReader, group: u32, path: &str) -> Option<RenderMethod> {
        let extension = blam_tags::paths::group_tag_to_extension(group)?;
        let tag = reader.load(path, extension, group.to_be_bytes()).ok()?;
        RenderMethod::from_tag(&tag).ok()
    }

    fn options_of(method: &RenderMethod) -> Vec<usize> {
        method.options.iter().map(|option| (*option).max(0) as usize).collect()
    }

    /// Both stages of `pass` through naga, its block where naga puts it;
    /// the error names what failed.
    fn validate(shaders: &Halo3Shaders, pass: &PassRef) -> Result<(), String> {
        let interface = pass.interface.as_deref().ok_or("a pass without an interface")?;
        for id in [Some(pass.vertex), pass.fragment].into_iter().flatten() {
            let stage = shaders.stage(id).ok_or("a pass naming a stage not kept")?;
            let module = naga_check(&stage.source, stage.stage)?;
            if let Some(error) = block_disagreement(&module, interface) {
                return Err(error);
            }
        }
        Ok(())
    }

    /// The gate (S-2): every structure material of `040_voi`'s BSPs, each
    /// level entry its definition has on `world` and `rigid` (water's own
    /// vertex for water), every decal of its decal palette on `world` and
    /// `flat world`, and the explicit shaders, translated, linked and
    /// validated in naga. Prints the passes and the distinct stage pairs
    /// (Phase 0 counted 645 core pipelines for the `intro` zone set, objects
    /// included: 7-phase0-measurements.md); fails on any refusal.
    #[test]
    fn halo3_040_voi_level_passes_validate_in_naga() {
        let Some(root) = kit_root(GameId::Halo3) else {
            return;
        };
        let source = kit_source_at(&root, GameId::Halo3);
        let reader = TagReader::new(&source);
        let Ok(scenario) = reader.load("levels\\solo\\040_voi\\040_voi", "scenario", *b"scnr") else {
            eprintln!("kit skipped: no levels\\solo\\040_voi\\040_voi.scenario");
            return;
        };
        let mut shaders = Halo3Shaders::new(&source);
        let mut methods: BTreeMap<String, (String, Vec<usize>)> = BTreeMap::new();
        let mut decals: BTreeMap<String, (String, Vec<usize>)> = BTreeMap::new();
        let mut bsps = 0;
        let root_struct = scenario.root();
        for bsp in blam_sim::tag_files::tag_fields::elements(root_struct, "structure bsps") {
            let Some(path) = bsp.read_tag_ref_path("structure bsp") else {
                continue;
            };
            let Ok(sbsp) = reader.load(&path, "scenario_structure_bsp", *b"sbsp") else {
                continue;
            };
            bsps += 1;
            for material in blam_sim::tag_files::tag_fields::elements(sbsp.root(), "materials") {
                let Some((group, method_path)) = material.read_tag_ref_with_group("render method") else {
                    continue;
                };
                if let Some(found) = method(&reader, group, &method_path) {
                    let options = options_of(&found);
                    methods.insert(method_path, (found.definition_path, options));
                }
            }
        }
        for palette in blam_sim::tag_files::tag_fields::elements(root_struct, "decal palette") {
            let Some(path) = palette.read_tag_ref_path("reference") else {
                continue;
            };
            let Ok(system) = reader.load(&path, "decal_system", *b"decs") else {
                continue;
            };
            for (at, decal) in blam_sim::tag_files::tag_fields::elements(system.root(), "decals").into_iter().enumerate() {
                // The layout names it `actual shader?`; the `?` is part of the name.
                let field = decal.field("actual shader?").or_else(|| decal.field("actual shader"));
                let Some(shader) = field.and_then(|field| field.as_struct()) else {
                    continue;
                };
                if let Ok(found) = RenderMethod::from_struct(&shader) {
                    let options = options_of(&found);
                    decals.insert(format!("{path}#{at}"), (found.definition_path, options));
                }
            }
        }
        let (mut passes, mut failures) = (0usize, Vec::new());
        // Tags that did not read, kept apart while `attempt` borrows `failures`.
        let mut unread: Vec<String> = Vec::new();
        let mut pairs: BTreeSet<(u64, u64)> = BTreeSet::new();
        let mut entries: BTreeMap<String, usize> = BTreeMap::new();
        let mut attempt = |shaders: &mut Halo3Shaders, made: Result<PassRef, String>, what: String, entry: &str| match made {
            Ok(pass) => match validate(shaders, &pass) {
                Ok(()) => {
                    passes += 1;
                    *entries.entry(entry.to_owned()).or_default() += 1;
                    pairs.insert((pass.vertex.0, pass.fragment.map_or(0, |id| id.0)));
                }
                Err(error) => failures.push(format!("{what}: {}", error.lines().take(4).collect::<Vec<_>>().join(" "))),
            },
            Err(error) => failures.push(format!("{what}: {error}")),
        };
        for (tag, (definition_path, options)) in &methods {
            let Some(definition) = shaders.definition(definition_path) else {
                unread.push(format!("{tag}: {definition_path} did not read"));
                continue;
            };
            let water = definition.name == "water";
            let level_entries: &[&str] = if water { &["static_per_vertex"] } else { &STRUCTURE_ENTRIES };
            let vertices: &[Halo3Vertex] = if water { &[Halo3Vertex::World] } else { &[Halo3Vertex::World, Halo3Vertex::Rigid] };
            for entry in level_entries.iter().filter(|entry| definition.entry_points.iter().any(|known| known.as_str() == **entry)) {
                for vertex in vertices {
                    let made = shaders.method_pass(&definition, options, entry, *vertex, &[]);
                    attempt(&mut shaders, made, format!("{tag} {entry} {vertex:?}"), entry);
                }
            }
        }
        for (tag, (definition_path, options)) in &decals {
            let Some(definition) = shaders.definition(definition_path) else {
                unread.push(format!("{tag}: {definition_path} did not read"));
                continue;
            };
            for vertex in [Halo3Vertex::World, Halo3Vertex::FlatWorld] {
                let made = shaders.method_pass(&definition, options, "default", vertex, &[]);
                attempt(&mut shaders, made, format!("{tag} default {vertex:?}"), "decal default");
            }
        }
        let explicit = [
            Halo3Explicit::PatchyFog,
            Halo3Explicit::ShadowApply(ShadowApplyQuality::Point),
            Halo3Explicit::ShadowApply(ShadowApplyQuality::Bilinear),
            Halo3Explicit::ShadowApply(ShadowApplyQuality::Faster),
            Halo3Explicit::ShadowApply(ShadowApplyQuality::Fancy),
            Halo3Explicit::ShadowGeometry,
            Halo3Explicit::Decorator(Halo3Decorator::Default),
            Halo3Explicit::Decorator(Halo3Decorator::NoWind),
            Halo3Explicit::Decorator(Halo3Decorator::Static),
            Halo3Explicit::Decorator(Halo3Decorator::Sun),
            Halo3Explicit::Decorator(Halo3Decorator::Wavy),
            Halo3Explicit::Decorator(Halo3Decorator::Shaded),
            Halo3Explicit::LensFlare,
        ];
        for shader in explicit {
            let made = shaders.explicit(shader, &[]);
            attempt(&mut shaders, made, format!("{shader:?}"), "explicit");
        }
        failures.extend(unread);
        eprintln!(
            "NOTE 040_voi: {bsps} BSPs, {} structure render methods, {} decals; {passes} passes valid, {} distinct stage pairs, {} failed",
            methods.len(),
            decals.len(),
            pairs.len(),
            failures.len()
        );
        for (entry, count) in &entries {
            eprintln!("NOTE 040_voi entry {entry}: {count}");
        }
        for failure in failures.iter().take(40) {
            eprintln!("NOTE 040_voi FAIL {failure}");
        }
        assert!(bsps > 0 && !methods.is_empty(), "040_voi's BSPs or materials did not read");
        assert!(failures.is_empty(), "{} level passes failed; the NOTE lines say which", failures.len());
    }

    /// `water_ripple`'s entries (W5): the underwater fog (`shadow_apply`)
    /// and the ripple slope (`dynamic_light`) translate, link and validate
    /// in naga on `s_ripple_vertex`; the fog's interface names the two
    /// frame textures and the constants `render_underwater_fog` sets, which
    /// `water.rs` binds by name. `ripple_apply` (`albedo`) reads the ripple
    /// structured buffer by `SV_InstanceID`, which nothing draws yet: its
    /// result is printed, not gated.
    #[test]
    fn halo3_water_ripple_entries_validate_in_naga() {
        let Some(root) = kit_root(GameId::Halo3) else {
            return;
        };
        let source = kit_source_at(&root, GameId::Halo3);
        let mut shaders = Halo3Shaders::new(&source);
        for entry in [WaterRippleEntry::Underwater, WaterRippleEntry::Slope] {
            let pass = shaders.explicit(Halo3Explicit::WaterRipple(entry), &[]).unwrap_or_else(|error| panic!("{entry:?}: {error}"));
            validate(&shaders, &pass).unwrap_or_else(|error| panic!("{entry:?}: {error}"));
            assert_eq!(pass.layout, RIPPLE_LAYOUT);
        }
        let fog = shaders.explicit(Halo3Explicit::WaterRipple(WaterRippleEntry::Underwater), &[]).unwrap();
        let interface = fog.interface.as_deref().unwrap();
        // Globals come out of the translator as `GlobalTexture_<name>`.
        let textures: Vec<&str> = interface.textures.iter().map(|t| t.name.strip_prefix("GlobalTexture_").unwrap_or(t.name.as_str())).collect();
        let members: Vec<&str> = interface.block.iter().flat_map(|b| b.members.iter().map(|m| m.name.as_str())).collect();
        eprintln!("NOTE underwater fog: textures {textures:?}; members {members:?}; attributes {}", interface.attributes.len());
        assert!(textures.contains(&"tex_ldr_buffer") && textures.contains(&"tex_depth_buffer"), "{textures:?}");
        for name in ["k_water_view_xform_inverse", "k_ps_camera_position", "k_ps_underwater_murkiness", "k_ps_underwater_fog_color"] {
            assert!(members.contains(&name), "{name} not in {members:?}");
        }
        assert!(interface.attributes.is_empty(), "the corners come from SV_VertexID: {:?}", interface.attributes);
        match shaders.explicit(Halo3Explicit::WaterRipple(WaterRippleEntry::Apply), &[]) {
            Ok(pass) => eprintln!("NOTE ripple_apply translates: {:?}", validate(&shaders, &pass)),
            Err(error) => eprintln!("NOTE ripple_apply does not translate (not drawn): {}", error.lines().next().unwrap_or("")),
        }
    }

    /// Water's shading pass carries the engine's tessellation switch
    /// (`k_is_water_tessellated`, `WaterPS`) and samples the wave
    /// displacement in its vertex stage, so `water.rs` draws the 15-level
    /// patch for it (W5). The control: a `shader` pass has neither.
    #[test]
    fn halo3_water_pass_declares_the_tessellation_switch() {
        let Some(root) = kit_root(GameId::Halo3) else {
            return;
        };
        let source = kit_source_at(&root, GameId::Halo3);
        let reader = TagReader::new(&source);
        let path = "levels\\multi\\riverworld\\shaders\\riverworld_water_rough";
        let Some(found) = method(&reader, u32::from_be_bytes(*b"rmw "), path) else {
            eprintln!("kit skipped: no {path}.shader_water");
            return;
        };
        let mut shaders = Halo3Shaders::new(&source);
        let definition = shaders.definition(&found.definition_path).expect("water's definition reads");
        let pass = shaders.method_pass(&definition, &options_of(&found), "static_per_vertex", Halo3Vertex::World, &[]).unwrap();
        assert_eq!(pass.layout, WATER_LAYOUT);
        let switch = |pass: &PassRef| {
            pass.interface.as_deref().and_then(|i| i.block.as_ref()).is_some_and(|b| b.members.iter().any(|m| m.name == "k_is_water_tessellated"))
        };
        assert!(switch(&pass), "water's block lacks k_is_water_tessellated");
        let vertex = shaders.stage(pass.vertex).unwrap();
        assert!(vertex.source.contains("wave_displacement_array"), "the vertex stage does not sample the displacement");
        let plain = shaders.definition("shaders\\shader").expect("shader's definition reads");
        let albedo = shaders.method_pass(&plain, &[0; 32], "albedo", Halo3Vertex::World, &[]).unwrap();
        assert!(!switch(&albedo), "a shader pass must not read as tessellated water");
    }

    /// Off the kit: `stipple` and an entry the definition lacks are refused,
    /// and the linked pass's stages meet (the pixel stage reads only what
    /// the vertex stage writes) for one Halo 3 `shader` template, which the
    /// kit sample in `harness/wgpu_sweeps.rs` covers more widely.
    #[test]
    fn halo3_a_shader_pass_is_linked_and_stipple_is_refused() {
        let Some(root) = kit_root(GameId::Halo3) else {
            return;
        };
        let source = kit_source_at(&root, GameId::Halo3);
        let mut shaders = Halo3Shaders::new(&source);
        let definition = shaders.definition("shaders\\shader").expect("Halo 3's shader definition reads");
        // Every category at its first option (extra entries are ignored).
        let options = vec![0; 32];
        let stipple = shaders.method_pass(&definition, &options, "stipple", Halo3Vertex::World, &[]).unwrap_err();
        assert!(stipple.contains("ODST"), "{stipple}");
        assert!(shaders.method_pass(&definition, &options, "no_such_entry", Halo3Vertex::World, &[]).is_err());
        let pass = shaders.halo3_passes(&definition, &options, "albedo", VertexKind::World).unwrap();
        assert!(pass.state.depth_write);
        assert_eq!(pass.layout, halo3_layout(Halo3Vertex::World));
        validate(&shaders, &pass).unwrap();
        let interface = pass.interface.as_deref().unwrap();
        assert!(interface.attributes.iter().any(|attribute| attribute.semantic == "POSITION0"));
        let lit = shaders.halo3_passes(&definition, &options, "static_sh", VertexKind::Rigid).unwrap();
        assert!(!lit.state.depth_write);
        assert_ne!(lit.vertex, pass.vertex, "another entry on another vertex is another stage");
        validate(&shaders, &lit).unwrap();
        let again = shaders.halo3_passes(&definition, &options, "albedo", VertexKind::World).unwrap();
        assert_eq!((again.vertex, again.fragment), (pass.vertex, pass.fragment), "a pass is translated once");
    }
}
