//! Reach's shaders for the wgpu renderer: render-method passes and the
//! engine's explicit shaders, translated from the kit's own HLSL with the
//! emitter's wgpu back end and linked so both stages of a pass agree on every
//! binding.
//!
//! Render-method passes go through S-2's [`Halo3Shaders`]: its
//! [`Gen3Sources`] reads the kit's dialect (Reach's include rule, `_standard_vs`,
//! no `maybe_calc_albedo`), so the same translator serves Reach. What differs is
//! here:
//!
//! - **The entries a level selects** (4-reach-digest.md section 4): `albedo`,
//!   `static_per_pixel`, `static_per_vertex`, `static_sh`,
//!   `static_per_vertex_color`, `static_prt_ambient`, the single-pass twins
//!   (`single_pass_per_pixel`, `_per_vertex`, `_single_probe`,
//!   `_single_probe_ambient`), `shadow_generate`, on `world` (clusters) and
//!   `rigid` (instances).
//! - **The explicit shaders**, which Reach keeps in folders of their own
//!   (`shaders\explicit\`, `shaders\shadows\`), each on the vertex type its
//!   `//@generate` line names: `screen_atm_fog` (explicit 128, five entries),
//!   `shadow_single_pass_apply` (144), `shadow_apply_*`, `patchy_fog` (56),
//!   `planar_fog` (142) and `render_instance_imposter` (117).
//!
//! A stage is kept by [`ShaderId`] (FNV-1a of its text, stage kind first),
//! as S-2 keeps its own.

use std::collections::HashMap;
use std::sync::Arc;

use crate::app::model_preview::gen3::shaders::Gen3Sources;
use blam_tags::render_method::RenderMethodDefinition;
use blam_shade::shader_compiler::shader_define_gen3::base_defines;
use crate::app::model_preview::next::games::halo3::shaders::{Halo3Shaders, Halo3Stage, Halo3Vertex};
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::VertexLayoutId;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_shade::hlsl::emit::{Backend, LinkedPass, Stage, TranslateOptions, link};
use blam_shade::interface::WgpuInterface;
use crate::core::source::TagSource;

/// The structure entries a Reach level's parts select, in the rmdf's names
/// (1-reach-level.md section 2.4; digest section 4). A definition without one
/// is skipped.
#[cfg(test)]
pub const LEVEL_ENTRIES: [&str; 11] = [
    "albedo",
    "static_per_pixel",
    "static_per_vertex",
    "static_sh",
    "static_per_vertex_color",
    "static_prt_ambient",
    "single_pass_per_pixel",
    "single_pass_per_vertex",
    "single_pass_single_probe",
    "single_pass_single_probe_ambient",
    "shadow_generate",
];

/// `s_screen_vertex`: the screen fog, the single-pass shadow apply, patchy
/// and planar fog (their sources make their own positions from
/// `SV_VertexID`).
pub const SCREEN_LAYOUT: VertexLayoutId = VertexLayoutId(0x0400);
/// `s_tiny_position_vertex`: the shadow apply boxes.
pub const TINY_POSITION_LAYOUT: VertexLayoutId = VertexLayoutId(0x0401);
/// `s_instance_imposter_vertex` (vertex type 26).
pub const INSTANCE_IMPOSTER_LAYOUT: VertexLayoutId = VertexLayoutId(0x0402);
/// The decorators' own fetch (`//@generate decorator`: "defined as 'world'
/// vertex type, even though it really doesn't have a vertex type").
pub const DECORATOR_LAYOUT: VertexLayoutId = VertexLayoutId(0x0403);

/// `shadow_apply`'s variants, by quality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReachShadowQuality {
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    Point,
    #[allow(dead_code)]
    Bilinear,
    #[allow(dead_code)]
    Faster,
    #[allow(dead_code)]
    Fancy,
    /// MCC's `high_quality_shadows`.
    #[allow(dead_code)]
    Hq,
}

/// An explicit shader a Reach level draws, with the entry its source
/// renames (`screen_atm_fog`'s `#define screen_atm_fog_with_lights_vs static_sh_vs` ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReachExplicit {
    /// Explicit 128. `albedo` builds the 256² fog table, `default` the strip,
    /// `static_sh` with lights, `static_per_vertex` with desaturation,
    /// `static_per_pixel` both (1-reach-level.md section 5.3).
    ScreenAtmFog(&'static str),
    /// Explicit 144: the shadow mask onto the single-pass output (stage 8).
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    ShadowSinglePassApply,
    #[allow(dead_code)]
    ShadowApply(ReachShadowQuality),
    /// Explicit 56; `default` or `albedo`.
    #[allow(dead_code)]
    PatchyFog(&'static str),
    /// Explicit 142; `default` (the volume) or `albedo` (full screen).
    PlanarFog(&'static str),
    /// Explicit 117: `default` the polygon, `albedo` the atlas card.
    InstanceImposter(&'static str),
    /// A decorator set's shader, `shaders\decorators\<file>` (the
    /// `render shader` option's, `get_decorator_explicit_shader`).
    Decorator(&'static str),
    /// Explicit 58, `shaders\water\water_ripple`, by entry: `shadow_apply`
    /// the underwater fog (`#define underwater_vs shadow_apply_vs`), `albedo`
    /// the ripple apply (`ripple_apply`'s entry 1), `dynamic_light` the
    /// ripple slope (`ripple_slope`'s entry 9), whose vertex function Reach
    /// renames `default_dynamic_light_vs` ([`Self::vertex_function`]).
    WaterRipple(&'static str),
    /// `rasterizer_globals`' explicit shader 61, `explicit\shield_impact`
    /// (`false`), or 119, `explicit\shield_impact_procedural_uv` (`true`):
    /// `default`, on the skinned vertex (`//@generate skinned`), as the GL
    /// preview's `read_reach_shield` translates them
    /// (`Gen3Sources::explicit_pass`). Its vertex stage samples the noise
    /// maps by the pixel stage's names, where the game binds the
    /// oscillation textures to the vertex samplers (`shield_pass`'s
    /// `PLASMA` → `OSCILLATION`): the vertex compile renames them
    /// ([`SHIELD_OSCILLATION`]), so the linked pass binds each apart.
    ShieldImpact(bool),
}

/// What the shield impact's vertex stage reads the oscillation textures as:
/// `#define shield_impact_noise_texture<i> shield_oscillation_texture<i>`
/// in its compile alone. `PIXEL_TEXTURE_AND_SAMPLER` hands its name on
/// unpasted, so the define reaches the declaration (`GlobalTexture_` +
/// the new name) and the sample alike.
pub const SHIELD_OSCILLATION: [(&str, &str); 2] =
    [("shield_impact_noise_texture1", "shield_oscillation_texture1"), ("shield_impact_noise_texture2", "shield_oscillation_texture2")];

impl ReachExplicit {
    /// The file's include path under `shaders\`, without `.hlsl`.
    fn file(self) -> &'static str {
        match self {
            Self::ScreenAtmFog(_) => "explicit\\screen_atm_fog",
            Self::ShadowSinglePassApply => "shadows\\shadow_single_pass_apply",
            Self::ShadowApply(ReachShadowQuality::Point) => "shadows\\shadow_apply_point",
            Self::ShadowApply(ReachShadowQuality::Bilinear) => "shadows\\shadow_apply_bilinear",
            Self::ShadowApply(ReachShadowQuality::Faster) => "shadows\\shadow_apply_faster",
            Self::ShadowApply(ReachShadowQuality::Fancy) => "shadows\\shadow_apply_fancy",
            Self::ShadowApply(ReachShadowQuality::Hq) => "shadows\\shadow_apply_hq",
            Self::PatchyFog(_) => "explicit\\patchy_fog",
            Self::PlanarFog(_) => "explicit\\planar_fog",
            Self::InstanceImposter(_) => "explicit\\render_instance_imposter",
            Self::Decorator(file) => file,
            Self::WaterRipple(_) => "water\\water_ripple",
            Self::ShieldImpact(false) => "explicit\\shield_impact",
            Self::ShieldImpact(true) => "explicit\\shield_impact_procedural_uv",
        }
    }

    /// The entry: `<entry>_vs` / `<entry>_ps`.
    fn entry(self) -> &'static str {
        match self {
            Self::ScreenAtmFog(entry)
            | Self::PatchyFog(entry)
            | Self::PlanarFog(entry)
            | Self::InstanceImposter(entry)
            | Self::WaterRipple(entry) => entry,
            Self::ShadowSinglePassApply | Self::ShadowApply(_) | Self::Decorator(_) | Self::ShieldImpact(_) => "default",
        }
    }

    /// The vertex function: `<entry>_vs`, but for the ripple slope's
    /// (`#define ripple_slope_vs default_dynamic_light_vs`).
    fn vertex_function(self) -> String {
        match self {
            Self::WaterRipple("dynamic_light") => "default_dynamic_light_vs".to_owned(),
            _ => format!("{}_vs", self.entry()),
        }
    }

    /// The vertex type and deform its `//@generate` line names, and the
    /// layout that reads it. Types without a deform of their own keep
    /// world's, which their sources never call.
    fn vertex(self) -> (&'static str, &'static str, VertexLayoutId) {
        match self {
            Self::ShadowApply(_) => ("s_tiny_position_vertex", "deform_tiny_position", TINY_POSITION_LAYOUT),
            Self::InstanceImposter(_) => ("s_instance_imposter_vertex", "deform_world", INSTANCE_IMPOSTER_LAYOUT),
            Self::Decorator(_) => ("s_world_vertex", "deform_world", DECORATOR_LAYOUT),
            // `//@generate ripple`: its own input struct, the corners from
            // `SV_VertexID` alone.
            Self::WaterRipple(_) => ("s_ripple_vertex", "deform_world", SCREEN_LAYOUT),
            Self::ShieldImpact(_) => ("s_skinned_vertex", "deform_skinned", super::materials::reach_skinned_layout().id()),
            Self::ScreenAtmFog(_) | Self::ShadowSinglePassApply | Self::PatchyFog(_) | Self::PlanarFog(_) => {
                ("s_screen_vertex", "deform_world", SCREEN_LAYOUT)
            }
        }
    }
}

/// FNV-1a over `text`, the stage kind first (S-2's identity of a stage).
fn shader_id(text: &str, stage: Stage) -> ShaderId {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let kind = [u8::from(stage == Stage::Pixel)];
    for byte in kind.iter().chain(text.as_bytes()) {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    ShaderId(hash)
}

/// What an explicit pass is translated from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ExplicitKey {
    shader: ReachExplicit,
    states: Vec<(String, u32)>,
}

/// A Reach kit's passes for the wgpu renderer, translated on first ask.
pub struct ReachShaders {
    methods: Halo3Shaders,
    /// The explicit shaders' own reader (S-2's sources are private to it).
    sources: Gen3Sources,
    stages: HashMap<ShaderId, Halo3Stage>,
    explicit: HashMap<ExplicitKey, Result<PassRef, Arc<str>>>,
}

impl ReachShaders {
    pub fn new(source: &TagSource) -> Self {
        Self { methods: Halo3Shaders::new(source), sources: Gen3Sources::new(source), stages: HashMap::new(), explicit: HashMap::new() }
    }

    /// The reader its explicit sources came through, for what a pass binds
    /// from tags (a method's parameter bitmaps: `ReachMaterial`).
    pub(in crate::app::model_preview) fn reader(&self) -> &crate::app::model_preview::load::TagReader {
        self.sources.reader()
    }

    /// The render method definition at `path`, read once.
    pub fn definition(&mut self, path: &str) -> Option<Arc<RenderMethodDefinition>> {
        self.methods.definition(path)
    }

    /// A stage a pass names: an explicit one's, else a render method's.
    pub fn stage(&self, id: ShaderId) -> Option<&Halo3Stage> {
        self.stages.get(&id).or_else(|| self.methods.stage(id))
    }

    /// `definition`'s pass for `entry` on `vertex`, its textures sharing
    /// sampler slots by `states` (S-2's `method_pass`; Reach's sources take
    /// no `maybe_calc_albedo`, so the blend never changes the pass).
    pub fn method_pass(&mut self, definition: &RenderMethodDefinition, options: &[usize], entry: &str, vertex: Halo3Vertex, states: &[(&str, u32)]) -> Result<PassRef, String> {
        self.methods.method_pass(definition, options, entry, vertex, states)
    }

    /// An explicit shader's pass: `<entry>_vs` and `<entry>_ps` of
    /// `shaders\<file>.hlsl` under Reach's base defines with the vertex type
    /// its source generates for.
    pub fn explicit(&mut self, shader: ReachExplicit, states: &[(&str, u32)]) -> Result<PassRef, String> {
        let key = ExplicitKey { shader, states: states.iter().map(|(name, id)| ((*name).to_owned(), *id)).collect() };
        if let Some(known) = self.explicit.get(&key) {
            return known.clone().map_err(|error| error.to_string());
        }
        let (vertex_type, deform, layout) = shader.vertex();
        let main = match shader {
            ReachExplicit::Decorator(file) => format!("#include \"decorators\\{file}.hlsl\"\n"),
            _ => format!("#include \"{}.hlsl\"\n", shader.file()),
        };
        // Reach's decorators pack a placement's position into one `uint`,
        // `POSITION1`, fed as one (`Gen3Sources::decorator_pass`).
        let integer_inputs: &[&str] = if matches!(shader, ReachExplicit::Decorator(_)) { &["POSITION1"] } else { &[] };
        let target = TranslateOptions { backend: Backend::Wgpu450, sampler_states: states, integer_inputs, ..TranslateOptions::default() };
        let dialect = self.sources.dialect();
        let entry = shader.entry();
        let mut compile = |stage: Stage, function: &str| {
            let mut defines = base_defines(dialect, 0, stage);
            for (name, value) in &mut defines {
                match name.as_str() {
                    "vertex_type" => vertex_type.clone_into(value),
                    "deform" => deform.clone_into(value),
                    _ => {}
                }
            }
            defines.push(("entry_point".to_owned(), entry.to_owned()));
            if matches!(shader, ReachExplicit::ShieldImpact(_)) && stage == Stage::Vertex {
                defines.extend(SHIELD_OSCILLATION.iter().map(|(from, to)| ((*from).to_owned(), (*to).to_owned())));
            }
            self.sources.compile_for(target, &defines, &main, function, stage)
        };
        let made = compile(Stage::Vertex, &shader.vertex_function())
            .and_then(|vertex| Ok((vertex, compile(Stage::Pixel, &format!("{entry}_ps"))?)))
            .and_then(|(vertex, pixel)| link(&vertex, &pixel, states))
            .map(|linked| self.keep(linked, layout))
            .map_err(|error| Arc::<str>::from(format!("{} {entry}: {error}", shader.file())));
        self.explicit.insert(key, made.clone());
        made.map_err(|error| error.to_string())
    }

    fn keep(&mut self, linked: LinkedPass, layout: VertexLayoutId) -> PassRef {
        let LinkedPass { vertex, pixel, interface } = linked;
        let vertex_id = shader_id(&vertex, Stage::Vertex);
        let pixel_id = shader_id(&pixel, Stage::Pixel);
        self.stages.entry(vertex_id).or_insert_with(|| Halo3Stage { source: Arc::from(vertex), stage: Stage::Vertex });
        self.stages.entry(pixel_id).or_insert_with(|| Halo3Stage { source: Arc::from(pixel), stage: Stage::Pixel });
        PassRef { vertex: vertex_id, fragment: Some(pixel_id), layout, interface: Some(Arc::<WgpuInterface>::new(interface)), state: PassState::default() }
    }
}

/// Every explicit shader [`ReachExplicit`] names, for the gate.
#[cfg(test)]
pub const EXPLICIT: [ReachExplicit; 20] = [
    ReachExplicit::ScreenAtmFog("albedo"),
    ReachExplicit::ScreenAtmFog("default"),
    ReachExplicit::ScreenAtmFog("static_sh"),
    ReachExplicit::ScreenAtmFog("static_per_vertex"),
    ReachExplicit::ScreenAtmFog("static_per_pixel"),
    ReachExplicit::ShadowSinglePassApply,
    ReachExplicit::ShadowApply(ReachShadowQuality::Point),
    ReachExplicit::ShadowApply(ReachShadowQuality::Bilinear),
    ReachExplicit::ShadowApply(ReachShadowQuality::Faster),
    ReachExplicit::ShadowApply(ReachShadowQuality::Fancy),
    ReachExplicit::ShadowApply(ReachShadowQuality::Hq),
    ReachExplicit::PatchyFog("default"),
    ReachExplicit::PatchyFog("albedo"),
    ReachExplicit::PlanarFog("default"),
    ReachExplicit::PlanarFog("albedo"),
    ReachExplicit::InstanceImposter("default"),
    ReachExplicit::InstanceImposter("albedo"),
    ReachExplicit::WaterRipple("shadow_apply"),
    ReachExplicit::WaterRipple("albedo"),
    ReachExplicit::WaterRipple("dynamic_light"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
    use crate::app::model_preview::load::TagReader;
    use crate::core::game::GameId;
    use blam_shade::hlsl::naga_check::{block_disagreement, naga_check};
    use blam_tags::render_method::RenderMethod;
    use std::collections::{BTreeMap, BTreeSet};

    fn method(reader: &TagReader, group: u32, path: &str) -> Option<RenderMethod> {
        let extension = blam_tags::paths::group_tag_to_extension(group)?;
        let tag = reader.load(path, extension, group.to_be_bytes()).ok()?;
        RenderMethod::from_tag(&tag).ok()
    }

    fn validate(shaders: &ReachShaders, pass: &PassRef) -> Result<(), String> {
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

    /// The gate: every structure material of `20_sword_slayer`'s BSPs, each
    /// level entry its definition has on `world` and `rigid`, and every
    /// explicit shader, translated with the wgpu back end, linked and
    /// validated in naga. Prints passes per entry and the distinct stage
    /// pairs; fails on any refusal (the failures are printed first).
    #[test]
    fn reach_sword_slayer_level_passes_validate_in_naga() {
        let Some(root) = kit_root(GameId::HaloReach) else {
            return;
        };
        let source = kit_source_at(&root, GameId::HaloReach);
        let reader = TagReader::new(&source);
        let Ok(scenario) = reader.load("levels\\multi\\20_sword_slayer\\20_sword_slayer", "scenario", *b"scnr") else {
            eprintln!("kit skipped: no levels\\multi\\20_sword_slayer\\20_sword_slayer.scenario");
            return;
        };
        let mut shaders = ReachShaders::new(&source);
        let mut methods: BTreeMap<String, (String, Vec<usize>)> = BTreeMap::new();
        let mut bsps = 0;
        for bsp in blam_sim::tag_files::tag_fields::elements(scenario.root(), "structure bsps") {
            let Some(path) = bsp.read_tag_ref_path("structure bsp") else { continue };
            let Ok(sbsp) = reader.load(&path, "scenario_structure_bsp", *b"sbsp") else { continue };
            bsps += 1;
            for material in blam_sim::tag_files::tag_fields::elements(sbsp.root(), "materials") {
                let Some((group, method_path)) = material.read_tag_ref_with_group("render method") else { continue };
                if let Some(found) = method(&reader, group, &method_path) {
                    let options = found.options.iter().map(|option| (*option).max(0) as usize).collect();
                    methods.insert(method_path, (found.definition_path, options));
                }
            }
        }
        let (mut passes, mut failures, mut water) = (0usize, Vec::new(), 0usize);
        let mut pairs: BTreeSet<(u64, u64)> = BTreeSet::new();
        let mut entries: BTreeMap<String, usize> = BTreeMap::new();
        for (tag, (definition_path, options)) in &methods {
            let Some(definition) = shaders.definition(definition_path) else {
                failures.push(format!("{tag}: {definition_path} did not read"));
                continue;
            };
            // Water draws on its own vertex type (MCC's type 18, stage 11:
            // 3-reach-carryover.md section 4.5), never on world or rigid.
            if definition.name == "water" {
                water += 1;
                continue;
            }
            for entry in LEVEL_ENTRIES.iter().filter(|entry| definition.entry_points.iter().any(|known| known.as_str() == **entry)) {
                for vertex in [Halo3Vertex::World, Halo3Vertex::Rigid] {
                    let made = shaders.method_pass(&definition, options, entry, vertex, &[]);
                    match made.and_then(|pass| validate(&shaders, &pass).map(|()| pass)) {
                        Ok(pass) => {
                            passes += 1;
                            *entries.entry((*entry).to_owned()).or_default() += 1;
                            pairs.insert((pass.vertex.0, pass.fragment.map_or(0, |id| id.0)));
                        }
                        Err(error) => failures.push(format!("{tag} {entry} {vertex:?}: {}", error.lines().take(4).collect::<Vec<_>>().join(" "))),
                    }
                }
            }
        }
        for shader in EXPLICIT {
            match shaders.explicit(shader, &[]).and_then(|pass| validate(&shaders, &pass)) {
                Ok(()) => {
                    passes += 1;
                    *entries.entry("explicit".to_owned()).or_default() += 1;
                }
                Err(error) => failures.push(format!("{shader:?}: {}", error.lines().take(4).collect::<Vec<_>>().join(" "))),
            }
        }
        eprintln!("NOTE 20_sword_slayer: {bsps} BSPs, {} structure render methods ({water} water, on their own vertex, skipped); {passes} passes valid, {} distinct stage pairs, {} failed", methods.len(), pairs.len(), failures.len());
        for (entry, count) in &entries {
            eprintln!("NOTE 20_sword_slayer entry {entry}: {count}");
        }
        for failure in failures.iter().take(40) {
            eprintln!("NOTE 20_sword_slayer FAIL {failure}");
        }
        assert!(bsps > 0 && !methods.is_empty(), "20_sword_slayer's BSPs or materials did not read");
        assert!(entries.get("static_per_pixel").is_some_and(|count| *count > 0), "no static_per_pixel pass: the gate would not see the lightmap entry");
        assert!(failures.is_empty(), "{} Reach level passes failed; the NOTE lines say which", failures.len());
    }

    /// Off a level: a pass is translated once, another entry is another
    /// stage, an entry the definition lacks is refused, and an explicit file
    /// that does not exist is refused (the control: the gate's explicit
    /// passes are real files, not refusals that agree).
    #[test]
    fn reach_passes_are_kept_once_and_missing_ones_refused() {
        let Some(root) = kit_root(GameId::HaloReach) else {
            return;
        };
        let source = kit_source_at(&root, GameId::HaloReach);
        let mut shaders = ReachShaders::new(&source);
        let definition = shaders.definition("shaders\\shader").expect("Reach's shader definition reads");
        let options = vec![0; 32];
        let albedo = shaders.method_pass(&definition, &options, "albedo", Halo3Vertex::World, &[]).unwrap();
        validate(&shaders, &albedo).unwrap();
        let again = shaders.method_pass(&definition, &options, "albedo", Halo3Vertex::World, &[]).unwrap();
        assert_eq!((again.vertex, again.fragment), (albedo.vertex, albedo.fragment));
        let lit = shaders.method_pass(&definition, &options, "static_sh", Halo3Vertex::Rigid, &[]).unwrap();
        assert_ne!(lit.vertex, albedo.vertex);
        assert!(shaders.method_pass(&definition, &options, "no_such_entry", Halo3Vertex::World, &[]).is_err());
        // The fog table entry: the other four need the emitter's struct cast
        // (notes-r-b-reach.md).
        let fog = shaders.explicit(ReachExplicit::ScreenAtmFog("albedo"), &[]).unwrap();
        assert_eq!(fog.layout, SCREEN_LAYOUT);
        validate(&shaders, &fog).unwrap();
        assert!(shaders.explicit(ReachExplicit::ScreenAtmFog("no_such_entry"), &[]).is_err(), "an entry the file lacks is refused");
    }
}
