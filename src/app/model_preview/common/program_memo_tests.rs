//! blam-shade's program memo in Baboon's loads: the Halo 3 and Reach
//! material passes a reflecting level load binds by.

use blam_shade::hlsl::program_memo::with_level_memo;

/// LOAD-PERF E: in a reflecting load, a Halo 3 material's pass is its
/// reflection alone (no text), with the uniforms and textures the same
/// pass has outside one; and a pass samples something (the control:
/// equal empty lists would agree too).
#[test]
fn a_reflecting_load_keeps_the_reflection_alone() {
    use blam_render::rasterizer::rasterizer_shader_definitions_gen3::Gen3Sources;
    use blam_sim::render_methods::render_method_types::read_gen3_definition as read_h3_definition;
    use crate::core::game::GameId;
    let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo3) else {
        eprintln!("skipping: no Halo 3 kit");
        return;
    };
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    let definition = read_h3_definition(&reader, "shaders\\shader").expect("the shader definition");
    // The first template's options, as its name spells them.
    let root = source.loose_root().expect("a loose kit").to_path_buf();
    let mut templates: Vec<String> = std::fs::read_dir(root.join("shaders/shader_templates"))
        .expect("the shader templates")
        .flatten()
        .filter_map(|entry| entry.file_name().to_string_lossy().strip_suffix(".render_method_template").map(str::to_owned))
        .collect();
    templates.sort();
    let options: Vec<usize> = templates[0].split('_').filter_map(|digit| digit.parse().ok()).collect();
    for entry in ["albedo", "static_sh"] {
        let outside = Gen3Sources::new(&crate::app::model_preview::load::render_host::render_host(), &source).pass(&definition, &options, entry, false).expect(entry);
        let (reflected, _) = with_level_memo(true, || Gen3Sources::new(&crate::app::model_preview::load::render_host::render_host(), &source).pass(&definition, &options, entry, false).expect(entry));
        assert!(reflected.vertex.is_empty() && reflected.pixel.is_empty(), "{entry}: a reflection has no text");
        assert_eq!(reflected.uniforms, outside.uniforms, "{entry}");
        assert_eq!(reflected.textures, outside.textures, "{entry}");
        assert!(!outside.textures.is_empty(), "{entry}: the pass samples something");
    }
}

/// LOAD-PERF E3: a level load's material binds, untranslated, every
/// texture and value the translated reflection bound (the same bitmap
/// and the same value): guardian's shaders (Halo 3) and 30_settlement's
/// (Reach). What it binds beyond them is printed. Control: outside a
/// level load the passes are translated.
#[test]
fn an_untranslated_material_binds_what_the_reflection_bound() {
    use crate::core::game::GameId;
    untranslated_binds(GameId::Halo3, "levels\\multi\\guardian\\guardian", 24);
    untranslated_binds(GameId::HaloReach, "levels\\multi\\30_settlement\\30_settlement", 400);
}

/// The first `limit` render methods `bsp` (a structure BSP's tag path)
/// lists, its clusters' and instances' alike.
fn untranslated_binds(game: crate::core::game::GameId, bsp: &str, limit: usize) {
    use blam_sim::models::models::RenderModelMaterial;
    let Some(source) = crate::app::model_preview::harness::kit::kit_source(game) else {
        eprintln!("skipping: no {game:?} kit");
        return;
    };
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    let tag = reader.load(bsp, "scenario_structure_bsp", *b"sbsp").expect("the BSP");
    let mut materials: Vec<RenderModelMaterial> = blam_sim::tag_files::tag_fields::elements(tag.root(), "materials")
        .iter()
        .filter_map(|material| material.read_tag_ref_with_group("render method").or_else(|| material.read_tag_ref_with_group("shader")))
        .map(|(group, path)| RenderModelMaterial { shader_path: path, shader_group: group, ..Default::default() })
        .collect();
    materials.dedup_by(|a, b| a.shader_path == b.shader_path);
    materials.truncate(limit);
    let resolve = || {
        let reader = crate::app::model_preview::load::TagReader::with_game_shaders(&source, true);
        let mut caches = crate::app::model_preview::materials::resolve_caches(&source);
        crate::app::model_preview::materials::resolve_model_textures_with(&reader, &mut caches, &materials)
    };
    let translated = resolve();
    let (untranslated, stats) = with_level_memo(true, resolve);
    // Only the shared passes a level load still translates (the shield
    // impact's), once each, are parsed: no program per material.
    println!("{game:?}: untranslated resolve of {} materials: {stats:?}", materials.len());
    assert!(stats.misses < 8, "{stats:?}");
    let mut compared = 0;
    let mut lost: Vec<String> = Vec::new();
    for ((material, old), new) in materials.iter().zip(&translated).zip(&untranslated) {
        let path = &material.shader_path;
        let (Some(old), Some(new)) = (old.gen3.as_ref(), new.gen3.as_ref()) else {
            assert_eq!(old.gen3.is_some(), new.gen3.is_some(), "{path}: resolved one way only");
            continue;
        };
        compared += 1;
        assert!(old.lit.pixel.is_empty() && new.lit.pixel.is_empty(), "{path}: no text either way");
        for texture in &old.textures {
            let found = new.textures.iter().find(|t| t.uniform == texture.uniform).unwrap_or_else(|| panic!("{path}: {} unbound", texture.uniform));
            use blam_sim::bitmaps::bitmap_images::Image;
            let same = match (&*found.image, &*texture.image) {
                (Image::Flat(a), Image::Flat(b)) => a.width == b.width && a.height == b.height && a.rgba == b.rgba,
                (Image::Cube { size: a, faces: fa }, Image::Cube { size: b, faces: fb }) => a == b && fa == fb,
                (Image::Volume { rgba: a, .. }, Image::Volume { rgba: b, .. }) => a == b,
                _ => false,
            };
            assert!(same, "{path}: {} another image", texture.uniform);
            assert_eq!(found.texels, texture.texels, "{path}: {} texels", texture.uniform);
        }
        // What a level pass then reads: the material's value, else an
        // unbound transform's identity (`unbound_xform`, as the passes'
        // own lookups take it).
        for (uniform, value) in &old.values {
            let read = new.values.get(uniform).cloned().or_else(|| blam_sim::render_methods::render_method_query::unbound_xform(uniform));
            if read.as_ref() != Some(value) {
                lost.push(format!("{path}: {uniform} was {value:?}, now {:?}", new.values.get(uniform)));
            }
        }
        assert_eq!(old.change_colors.iter().filter(|c| !new.change_colors.contains(c)).count(), 0, "{path}: change colours");
        let extra_values: Vec<&String> = new.values.keys().filter(|u| !old.values.contains_key(*u)).collect();
        let extra_textures: Vec<&String> = new.textures.iter().map(|t| &t.uniform).filter(|u| !old.textures.iter().any(|t| t.uniform == **u)).collect();
        if !extra_values.is_empty() || !extra_textures.is_empty() {
            println!("{path}: also binds values {extra_values:?}, textures {extra_textures:?}");
        }
        // Which of those a level entry's own wgpu pass reads: what the
        // level drew from zero before (LOAD-PERF E3's picture change).
        let extension = blam_tags::paths::group_tag_to_extension(material.shader_group).unwrap_or("shader");
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        if let Ok(tag) = reader.load(path, extension, material.shader_group.to_be_bytes())
            && let Ok(method) = blam_tags::render_method::RenderMethod::from_tag(&tag)
            && let Some(definition) = blam_sim::render_methods::render_method_types::read_gen3_definition(&reader, &method.definition_path)
        {
            let options: Vec<usize> = method.options.iter().map(|o| (*o).max(0) as usize).collect();
            let mut sources = blam_render::rasterizer::rasterizer_shader_definitions_gen3::Gen3Sources::new(&crate::app::model_preview::load::render_host::render_host(), &source);
            for entry in ["albedo", "static_per_pixel", "static_per_vertex", "static_sh"] {
                if !definition.entry_points.iter().any(|e| e == entry) {
                    continue;
                }
                let Ok((vertex, pixel)) = sources.translate_entry_for(blam_shade::hlsl::emit::Backend::Wgpu450, &[], &definition, &options, entry, 0, false) else { continue };
                let read: Vec<&String> = extra_values
                    .iter()
                    .copied()
                    .filter(|name| vertex.uniforms.iter().chain(&pixel.uniforms).any(|(u, _)| u == *name))
                    .collect();
                if !read.is_empty() {
                    println!("{path} {entry}: its wgpu pass reads {read:?}: old {:?}, new {:?}", read.iter().map(|n| old.values.get(*n)).collect::<Vec<_>>(), read.iter().map(|n| new.values.get(*n)).collect::<Vec<_>>());
                }
            }
        }
    }
    for line in &lost {
        println!("LOST {line}");
    }
    assert!(compared > 5, "{game:?}: {compared} materials compared");
    assert!(lost.is_empty(), "{game:?}: {} values the reflection bound are not bound", lost.len());
}

