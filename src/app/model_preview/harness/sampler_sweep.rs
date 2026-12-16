//! Whether every kit material's drawn passes fit a stage's
//! [`MAX_SAMPLERS`] sampler bindings once the app groups their textures by
//! real sampler state, as the wgpu back end counts them
//! ([`SamplerSlots`]: textures of one state id share a slot, any texture the
//! groups leave out has its own). The shader sweep (`wgpu_sweeps`)
//! translates with no states, so it cannot say; this walks the materials.
//!
//! Each material's passes are reflected first (cached by template or
//! material shader): a pass of at most 16 textures fits whatever the states.
//! Only a pass past 16 resolves its material as the app does
//! (`resolve_model_textures_with`, Game Shaders on) and counts its slots
//! with the app's groups:
//! - Halo 3, ODST, Reach: `halo3::materials::sampler_groups` (objects, and
//!   Reach's structure), and the level layers'
//!   `level_frame::level_sampler_groups` (the layer passes, Reach's water
//!   among them: `reach_compose` hands Reach's water layer
//!   `Halo3LayerMaterials`);
//! - Halo 4, H2AMP: `halo4::materials::material_sampler_groups` (the
//!   material's maps, then the engine's two lightmap groups).
//!
//! `SAMPLER_SWEEP=<stride>` (1 for every material) walks every `stride`th
//! material tag of each kit, prints a `REFUSE` line per pass past 16 slots
//! and a `NOTE` summary per game, and fails on any refusal. Without it, a
//! fixed sample per game runs.
#[allow(unused_imports)]
use blam_render::render::views::render_player_view::level_sampler_groups;

use blam_sim::render::render_blend::RenderMethodDefinitionBlend;
use super::kit::{kit_root, kit_source_at, tags_under};
use super::wgpu_sweeps::h4_reflect;
use blam_sim::models::models::RenderModelMaterial;
use blam_tags::render_method::AlphaBlendMode;
use blam_tags::render_method::RenderMethodDefinition;
use blam_render::render_methods::render_method_submit::Gen3Material;
use blam_render::rasterizer::rasterizer_shader_definitions_gen3::Gen3Sources;
use blam_shade::shader_compiler::shader_compiler_gen3::VERTEX_RIGID;
use blam_shade::shader_compiler::shader_compiler_gen3::VERTEX_SKINNED;
use blam_sim::render_methods::render_method_types::read_gen3_definition as read_h3_definition;
use blam_shade::shader_compiler::material_shader_halo4::{H4_DEFINES, H4ShaderSource};
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::materials::{resolve_caches, resolve_model_textures_with};
use crate::core::game::GameId;
use blam_shade::hlsl::emit::Stage;
use blam_shade::hlsl::parse::Program;
use blam_shade::hlsl::wgpu_layout::SamplerSlots;
use blam_shade::interface::MAX_SAMPLERS;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// A pass's textures (both stages', each once), or why it did not reflect.
type Union = Result<Rc<Vec<String>>, String>;

#[derive(Default)]
struct Tally {
    materials: usize,
    /// Material tags that did not read or name no definition or shader.
    unread: usize,
    passes: usize,
    /// Passes that did not reflect (the shader sweep's to judge).
    unreflected: usize,
    /// Passes past 16 textures: those whose states decide.
    candidates: usize,
    /// Materials with a candidate pass whose resolve gave no Game Shaders material.
    unresolved: usize,
    /// Passes past 16 slots, by grouping (`object`, `level`).
    refused: HashMap<&'static str, usize>,
    /// Materials with a refused pass.
    refused_materials: usize,
    /// The most slots any candidate pass took, by grouping, with the first
    /// pass to take that many.
    most: HashMap<&'static str, (u32, String)>,
    /// The first material with a pass past 16 textures (the sample's pick).
    first: Option<String>,
}

impl Tally {
    fn report(&self, game: GameId) {
        let mut refused: Vec<_> = self.refused.iter().collect();
        refused.sort();
        let mut most: Vec<_> = self.most.iter().collect();
        most.sort();
        eprintln!(
            "NOTE {game:?} SAMPLERS materials {} (unread {}), passes {} (unreflected {}), past 16 textures {} (unresolved materials {}), refused {refused:?} in {} materials, most slots {most:?}, first past 16 textures {:?}",
            self.materials, self.unread, self.passes, self.unreflected, self.candidates, self.unresolved, self.refused_materials, self.first
        );
    }

    fn refusals(&self) -> usize {
        self.refused.values().sum()
    }
}

/// The slots `textures` take under `groups`, as [`SamplerSlots`] hands them out.
fn slot_count(textures: &[String], groups: &[(String, u32)]) -> u32 {
    let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
    let mut slots = SamplerSlots::new(&states);
    for texture in textures {
        slots.slot(texture);
    }
    slots.count()
}

/// Both stages' textures, each once, vertex stage first.
fn union(vertex: &[(String, blam_shade::hlsl::parse::TextureKind)], pixel: &[(String, blam_shade::hlsl::parse::TextureKind)]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (name, _) in vertex.iter().chain(pixel) {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    names
}

/// A candidate pass counted under `groups`: refused past [`MAX_SAMPLERS`],
/// printed with its textures and their ids.
fn count_pass(tally: &mut Tally, grouping: &'static str, what: &str, textures: &[String], groups: &[(String, u32)]) -> bool {
    let count = slot_count(textures, groups);
    let most = tally.most.entry(grouping).or_default();
    if count > most.0 {
        *most = (count, what.to_owned());
    }
    if count < MAX_SAMPLERS {
        return false;
    }
    let listed: Vec<String> = textures
        .iter()
        .map(|name| match groups.iter().find(|(known, _)| known == name) {
            Some((_, id)) => format!("{name}={id}"),
            None => format!("{name}=own"),
        })
        .collect();
    let verdict = if count > MAX_SAMPLERS { "REFUSE" } else { "AT-LIMIT" };
    eprintln!("{verdict} {what} {grouping}: {count} slots among {} textures: {}", textures.len(), listed.join(" "));
    if count == MAX_SAMPLERS {
        return false;
    }
    *tally.refused.entry(grouping).or_default() += 1;
    true
}

/// `path` (a tag path) resolved as the app's object builder resolves a
/// part's material: its Game Shaders material, or why not.
fn resolve(reader: &TagReader, caches: &mut crate::app::model_preview::materials::ResolveCaches, path: &str, group: u32) -> Result<Arc<Gen3Material>, String> {
    let wanted = RenderModelMaterial { shader_path: path.to_owned(), shader_group: group, ..Default::default() };
    let resolved = resolve_model_textures_with(reader, caches, &[wanted]).remove(0);
    resolved.gen3.ok_or_else(|| resolved.description.game_shaders_error.or(resolved.description.error).unwrap_or_default())
}

/// Every `stride`th material tag of `extensions` under `root`, in order.
fn material_tags(root: &std::path::Path, extensions: &[&str], stride: usize) -> Vec<(String, String)> {
    let mut tags: Vec<(String, String)> = extensions
        .iter()
        .flat_map(|extension| tags_under(root, root, extension).into_iter().map(|path| (path, (*extension).to_owned())))
        .collect();
    tags.sort();
    tags.into_iter().step_by(stride.max(1)).collect()
}

/// A render method family: its definition, the vertex types the sweep
/// reflects (world, and skinned or rigid as it lists them), and each
/// definition entry's engine index.
struct Family {
    definition: RenderMethodDefinition,
    vertex_types: Vec<usize>,
    indices: Vec<(String, usize)>,
}

fn read_family(reader: &TagReader, path: &str) -> Option<Rc<Family>> {
    let definition = read_h3_definition(reader, path)?;
    let rmdf = reader.load(path, "render_method_definition", *b"rmdf").ok()?;
    let listed: Vec<String> = blam_sim::tag_files::tag_fields::elements(rmdf.root(), "vertex_types")
        .into_iter()
        .filter_map(|element| element.read_enum_option("vertex type"))
        .collect();
    let vertex_types = if definition.name == "water" {
        vec![0]
    } else {
        [(0, "world"), (VERTEX_RIGID, "rigid"), (VERTEX_SKINNED, "skinned")]
            .into_iter()
            .filter(|(_, name)| listed.iter().any(|kind| kind == name))
            .map(|(index, _)| index)
            // Rigid reads what skinned does; skinned is what objects draw on.
            .filter(|index| *index != VERTEX_RIGID || !listed.iter().any(|kind| kind == "skinned"))
            .collect()
    };
    let indices = blam_sim::tag_files::tag_fields::elements(rmdf.root(), "entry_points")
        .into_iter()
        .filter_map(|entry| Some((entry.read_enum_option("entry point")?, usize::try_from(entry.read_int_any("entry point")?).ok()?)))
        .collect();
    Some(Rc::new(Family { definition, vertex_types, indices }))
}

/// The entries of `family` the template for `options` compiles (all its
/// entries where the template does not read), as the game draws them.
fn compiled_entries(reader: &TagReader, family_path: &str, family: &Family, options: &[usize]) -> Vec<String> {
    let name: String = options.iter().map(|option| format!("_{option}")).collect();
    let template = format!("{family_path}_templates\\{name}");
    let rmt2 = reader
        .load(&template, "render_method_template", *b"rmt2")
        .ok()
        .and_then(|tag| blam_tags::render_method::RenderMethodTemplate::from_tag(&tag).ok());
    family
        .definition
        .entry_points
        .iter()
        .filter(|entry| {
            let Some(rmt2) = &rmt2 else { return true };
            family
                .indices
                .iter()
                .find(|(raw, _)| raw == *entry || raw.replace(' ', "_") == **entry)
                .and_then(|&(_, index)| rmt2.entry_points.get(index))
                .is_some_and(|at| at.count() > 0)
        })
        .cloned()
        .collect()
}

/// One Halo 3, ODST or Reach kit.
fn sweep_gen3(game: GameId, stride: usize, only: Option<&[&str]>) -> Option<Tally> {
    const EXTENSIONS: [&str; 14] = [
        "shader", "shader_terrain", "shader_decal", "shader_foliage", "shader_halogram", "shader_custom", "shader_water",
        "shader_cortana", "shader_screen", "shader_black", "shader_glass", "shader_fur", "shader_fur_stencil", "shader_mux",
    ];
    let root = kit_root(game)?;
    let source = kit_source_at(&root, game);
    let reader = TagReader::new(&source);
    let mut caches = resolve_caches(&source);
    let mut sources = Gen3Sources::new(&crate::app::model_preview::load::render_host::render_host(), &source);
    // Layer passes (transparents, Reach's water) draw through
    // `Halo3LayerMaterials` in every gen3 game, grouped by the method's bitmaps.
    let level_layers = true;
    let mut families: HashMap<String, Option<Rc<Family>>> = HashMap::new();
    let mut unions: HashMap<(String, Vec<usize>, String, usize), Union> = HashMap::new();
    let mut tally = Tally::default();
    let tags = match only {
        Some(paths) => paths.iter().map(|path| {
            let (path, extension) = path.rsplit_once('.').unwrap_or((*path, "shader"));
            (path.to_owned(), extension.to_owned())
        }).collect(),
        None => material_tags(&root, &EXTENSIONS, stride),
    };
    for (path, extension) in tags {
        tally.materials += 1;
        let Some(group) = crate::core::document::value::extension_to_group_tag_in_game(&extension, Some(game)) else {
            tally.unread += 1;
            continue;
        };
        let Some(method) = reader
            .load(&path, &extension, group.to_be_bytes())
            .ok()
            .and_then(|tag| blam_tags::render_method::RenderMethod::from_tag(&tag).ok())
        else {
            tally.unread += 1;
            continue;
        };
        let family_path = method.definition_path.clone();
        let Some(family) = families.entry(family_path.clone()).or_insert_with(|| read_family(&reader, &family_path)).clone() else {
            tally.unread += 1;
            continue;
        };
        // As `Halo3Material::new_with` reads them: the tag's own options.
        let options: Vec<usize> = method.options.iter().map(|option| (*option).max(0) as usize).collect();
        let own_albedo = family.definition.blend(&options) != AlphaBlendMode::Opaque;
        let mut candidates: Vec<(String, Rc<Vec<String>>)> = Vec::new();
        for entry in compiled_entries(&reader, &family_path, &family, &options) {
            for &vertex_type in &family.vertex_types {
                tally.passes += 1;
                let key = (family_path.clone(), options.clone(), entry.clone(), vertex_type);
                let found = unions
                    .entry(key)
                    .or_insert_with(|| {
                        sources
                            .reflect_entry_for(&family.definition, &options, &entry, vertex_type, own_albedo)
                            .map(|(vertex, pixel)| Rc::new(union(&vertex.textures, &pixel.textures)))
                    })
                    .clone();
                match found {
                    Ok(textures) if textures.len() as u32 > MAX_SAMPLERS => candidates.push((format!("{entry} vertex {vertex_type}"), textures)),
                    Ok(_) => {}
                    Err(_) => tally.unreflected += 1,
                }
            }
        }
        if candidates.is_empty() {
            continue;
        }
        tally.candidates += candidates.len();
        tally.first.get_or_insert_with(|| format!("{path}.{extension}"));
        let mut refused = false;
        match resolve(&reader, &mut caches, &path, group) {
            Ok(gen3) => {
                let groups = blam_render::render_methods::render_method_submit::sampler_groups(&gen3);
                for (pass, textures) in &candidates {
                    refused |= count_pass(&mut tally, "object", &format!("{game:?} {path}.{extension} {pass}"), textures, &groups);
                }
            }
            Err(error) => {
                tally.unresolved += 1;
                eprintln!("UNRESOLVED {game:?} {path}.{extension}: {error}");
            }
        }
        if level_layers {
            let resolved = reader.render_method_definition(&family_path).map(|rmdf| {
                blam_tags::render_method::ResolvedRenderMethod::resolve(&method, &rmdf, |option| reader.render_method_option(option).map(|o| (*o).clone()))
            });
            if let Some(resolved) = resolved {
                let groups = blam_render::render::views::render_player_view::level_sampler_groups(&method, &resolved, reader.source().game());
                for (pass, textures) in &candidates {
                    refused |= count_pass(&mut tally, "level", &format!("{game:?} {path}.{extension} {pass}"), textures, &groups);
                }
            }
        }
        tally.refused_materials += usize::from(refused);
    }
    Some(tally)
}

/// One Halo 4 or H2AMP kit: each material's shader's techniques, on the
/// world, rigid and skinned vertices.
fn sweep_h4(game: GameId, stride: usize, only: Option<&[&str]>) -> Option<Tally> {
    let root = kit_root(game)?;
    let source = kit_source_at(&root, game);
    let reader = TagReader::new(&source);
    let mut caches = resolve_caches(&source);
    let group = crate::core::document::value::extension_to_group_tag_in_game("material", Some(game))?;
    let mut programs: HashMap<String, Option<Rc<Program>>> = HashMap::new();
    let mut unions: HashMap<(String, String, String), Union> = HashMap::new();
    let mut tally = Tally::default();
    let tags: Vec<String> = match only {
        Some(paths) => paths.iter().map(|path| (*path).to_owned()).collect(),
        None => material_tags(&root, &["material"], stride).into_iter().map(|(path, _)| path).collect(),
    };
    for path in tags {
        tally.materials += 1;
        let Ok(tag) = reader.load(&path, "material", group.to_be_bytes()) else {
            tally.unread += 1;
            continue;
        };
        let shader = blam_tags::material::Material::from_tag(&tag).shader;
        let Some(program) = programs
            .entry(shader.clone())
            .or_insert_with(|| H4ShaderSource::read(&reader, &shader).and_then(|source| source.program(&H4_DEFINES)).ok().map(Rc::new))
            .clone()
        else {
            tally.unread += 1;
            continue;
        };
        let mut candidates: Vec<(String, Rc<Vec<String>>)> = Vec::new();
        for technique in &program.techniques {
            for (pass, _) in &technique.passes {
                if !matches!(&**pass, "world" | "rigid" | "skinned") {
                    continue;
                }
                let key = (shader.clone(), technique.name.to_string(), pass.to_string());
                let found = unions
                    .entry(key)
                    .or_insert_with(|| {
                        let vertex = h4_reflect(&program, &technique.name, pass, Stage::Vertex)?;
                        let pixel = h4_reflect(&program, &technique.name, pass, Stage::Pixel)?;
                        Ok(Rc::new(union(&vertex.textures, &pixel.textures)))
                    })
                    .clone();
                match found {
                    // Depth-only: no material technique draws that way.
                    Err(error) if error.starts_with("no ps in") => {}
                    Err(_) => {
                        tally.passes += 1;
                        tally.unreflected += 1;
                    }
                    Ok(textures) => {
                        tally.passes += 1;
                        if textures.len() as u32 > MAX_SAMPLERS {
                            candidates.push((format!("{} {pass}", technique.name), textures));
                        }
                    }
                }
            }
        }
        if candidates.is_empty() {
            continue;
        }
        tally.candidates += candidates.len();
        tally.first.get_or_insert_with(|| path.clone());
        match resolve(&reader, &mut caches, &path, group) {
            Ok(gen3) => {
                let groups = blam_render::render_methods::render_method_submit_halo4::material_sampler_groups(&gen3);
                let mut refused = false;
                for (pass, textures) in &candidates {
                    refused |= count_pass(&mut tally, "object", &format!("{game:?} {path}.material ({shader}) {pass}"), textures, &groups);
                }
                tally.refused_materials += usize::from(refused);
            }
            Err(error) => {
                tally.unresolved += 1;
                eprintln!("UNRESOLVED {game:?} {path}.material: {error}");
            }
        }
    }
    Some(tally)
}

/// Every swept kit's materials (`SAMPLER_SWEEP=<stride>`), or the fixed
/// sample, through the app's sampler groups: no drawn pass may need more
/// than [`MAX_SAMPLERS`] slots.
#[test]
fn sampler_groups_fit_every_kit_material_pass() {
    let stride: Option<usize> = std::env::var("SAMPLER_SWEEP").ok().map(|value| value.parse().expect("SAMPLER_SWEEP=<stride>"));
    // The sample: one material a game, each with a pass past 16 textures,
    // so the resolve and the grouping run (each the first such material of
    // its kit in the full sweep). Reach's is the most slots of any kit:
    // m70's molten metal water, 18 textures.
    let sample: [(GameId, &[&str]); 5] = [
        (GameId::Halo3, &["levels\\dlc\\bunkerworld\\shaders\\nature\\ground.shader_terrain"]),
        (GameId::Halo3Odst, &["levels\\atlas\\sc110\\shaders\\park_bowl_1.shader_terrain"]),
        (GameId::HaloReach, &["levels\\solo\\m70\\shaders\\water\\m70_molten_metal.shader_water"]),
        (GameId::Halo4, &["environments\\multi\\covenant\\cov_teleport_pod_001_mp\\cov_teleport_pod_001_mp_metal"]),
        (GameId::Halo2Amp, &["environments\\shared\\crates\\unsc\\unsc_fuel_canister\\material\\unsc_fuel_canister_dmg"]),
    ];
    let mut refusals = 0;
    for (game, only) in sample {
        let only = if stride.is_some() { None } else { Some(only) };
        let stride = stride.unwrap_or(1);
        let tally = if matches!(game, GameId::Halo4 | GameId::Halo2Amp) { sweep_h4(game, stride, only) } else { sweep_gen3(game, stride, only) };
        let Some(tally) = tally else { continue };
        tally.report(game);
        if only.is_some() {
            // The sample's material read, resolved and had a pass past 16
            // textures, so the grouping was what decided it.
            assert_eq!((tally.unread, tally.unresolved), (0, 0), "{game:?}: the sample material did not read or resolve");
            assert!(tally.candidates > 0, "{game:?}: the sample material has no pass past {MAX_SAMPLERS} textures");
        }
        refusals += tally.refusals();
    }
    assert_eq!(refusals, 0, "material passes past {MAX_SAMPLERS} samplers; the REFUSE lines above say which");
}

/// What Reach's water layer binds each texture of its pass to
/// (`Halo3LayerMaterials`, as `reach_compose` hands it to
/// `reach_water_layer_with`): the bitmap key, or the stand-in a name the
/// method gives no bitmap falls to. Printed, for the water shaders named.
fn reach_water_bindings(paths: &[&str], entry: &str) -> Vec<(String, Vec<(String, String)>)> {
    use blam_render::render::views::render_player_view::Halo3LayerMaterials;
    use blam_render::render::views::render_player_view::Halo3LevelState;
    use blam_render::rasterizer::rasterizer_shader_definitions::Halo3Vertex;
    use blam_render::render::render::LayerMaterials;
    use blam_render::render::render::MethodRef;
    use blam_render::render_methods::render_method_submit::VertexKind;
    let Some(root) = kit_root(GameId::HaloReach) else { return Vec::new() };
    let source = kit_source_at(&root, GameId::HaloReach);
    let definitions = crate::core::bundled::locate_definitions_root();
    let mut materials = Halo3LayerMaterials::new(&crate::app::model_preview::load::render_host::render_host(), &source, &definitions, Arc::new(Halo3LevelState::default()));
    paths
        .iter()
        .map(|path| {
            let (inner, at) = materials
                .method(&MethodRef::Tag { group: "shader_water", path }, Halo3Vertex::World, entry)
                .unwrap_or_else(|| panic!("{path} {entry}: no layer material"));
            let pass = inner.pass(at, VertexKind::World).expect("the layer's pass");
            let interface = pass.interface.expect("an interface");
            let bound = interface
                .textures
                .iter()
                .zip(inner.textures(at))
                .map(|(binding, texture)| (binding.name.clone(), format!("{}#{}", texture.key.tag, texture.key.image)))
                .collect();
            ((*path).to_owned(), bound)
        })
        .collect()
}

/// Reach's water layer binds each map its options declare to the bitmap
/// the method names: `forge_halo_ocean_water` (reflection `static`, foam
/// `paint`) binds its `environment_map` and both foam maps. A map its
/// options leave undeclared binds no bitmap, as the game routes none to it:
/// the control is `bump_map` and `bump_detail_map`, which the ocean's tag
/// names (`directional_wave_zbump`) but its waveshape `default` does not
/// declare (only `waveshape_bump` does), and all five on m70's molten metal
/// (waveshape `default`, reflection and foam `none`), whose tag's stale
/// bump entries name none. The engine's own textures (lightmap, ripple
/// slope, cluster cubemap) are the frame's to bind
/// (`ReachWaterMaterial::draw_textures`), not the layer's.
#[test]
fn reach_water_layer_binds_the_maps_its_options_declare() {
    const OCEAN: &str = "levels\\multi\\forge_halo\\shaders\\water\\forge_halo_ocean_water";
    const MOLTEN: &str = "levels\\solo\\m70\\shaders\\water\\m70_molten_metal";
    let bound = reach_water_bindings(&[OCEAN, MOLTEN], "single_pass_per_pixel");
    if bound.is_empty() {
        return;
    }
    let key = |path: &str, name: &str| -> String {
        let (_, textures) = bound.iter().find(|(known, _)| known == path).expect("the shader was bound");
        let name = format!("UserParameterTexture_{name}");
        textures.iter().find(|(known, _)| *known == name).map(|(_, key)| key.clone()).unwrap_or_else(|| panic!("{path}: no {name}"))
    };
    for (path, textures) in &bound {
        for (name, key) in textures {
            eprintln!("BIND {path} {name} -> {key}");
        }
    }
    for (name, bitmap) in [
        ("environment_map", "levels\\multi\\forge_halo\\bitmaps\\forge_halo_cubemap_ocean:Cube#0"),
        ("foam_texture", "levels\\multi\\forge_halo\\bitmaps\\water\\big_foam:D2#0"),
        ("foam_texture_detail", "levels\\multi\\forge_halo\\bitmaps\\water\\forge_halo_foam_alt_foam:D2#0"),
    ] {
        assert_eq!(key(OCEAN, name), bitmap, "the ocean's declared {name}");
    }
    let unbound = |key: &str| key.starts_with("halo3:constant:");
    for name in ["bump_map", "bump_detail_map"] {
        assert!(unbound(&key(OCEAN, name)), "control: the ocean's {name} is named but undeclared: {}", key(OCEAN, name));
    }
    for name in ["bump_map", "bump_detail_map", "foam_texture", "foam_texture_detail", "environment_map"] {
        assert!(unbound(&key(MOLTEN, name)), "m70's undeclared {name}: {}", key(MOLTEN, name));
    }
}
