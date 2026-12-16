use blam_render::gpu_particle::light_volume_gpu_halo4::H4LightVolume as _;
use blam_render::gpu_particle::particle_block_halo4::{H4ParticleModel, read_h4_particle_render};
use blam_render::render_methods::render_method_submit_halo4::H4EffectMaterial;
use blam_sim::effects::light_volumes::Gen3VolumeInput;
use blam_sim::effects::particles::particle_definitions_halo4::{DEPTH_FADE, LIGHTMAP_LIT, STATIC_FRAME, UNIT_QUAD};
use blam_sim::tag_files::tag_fields::elements;
use blam_tags::material::MaterialAlphaBlendMode;
use crate::app::export::load_referenced_tag_from_source;
use crate::app::model_preview::gen3::effects::light_volumes::read_definition;
use crate::app::model_preview::gen3::effects::light_volumes::tests::{
    at, definition, fixed, has_no_reach_parts, own_row, reading, view,
};
use crate::app::model_preview::harness::kit::{kit_root, kit_source, tags_under};
use crate::core::game::GameId;

/// The rifle's casing packs into `mesh_vertices` so that the shader's
/// unpack (`UnpackUShort4N`, `UnpackUShort2N`, `UnpackHalf4`, then the
/// compression constants) gives back each strip vertex.
#[test]
fn the_rifle_casing_unpacks_to_its_strip() {
    let Some(root) = kit_root(GameId::Halo4) else {
        return;
    };
    let path = root.join("fx/reach/particles/models/weapons/bullet_casings/sniper_rifle/sniper_rifle.particle_model");
    let strip =
        blam_tags::particle_model_strip(&blam_tags::TagFile::read(&path).unwrap()).unwrap();
    let model = H4ParticleModel::of(&strip).unwrap();
    assert_eq!(model.vertex_count, 78);
    assert_eq!(model.variants[0], [1.0, 78.0, 0.0, 0.0]);
    assert_eq!(model.variants[1], [0.0, 77.0, 0.0, 0.0]);
    assert_eq!(model.vertices.len(), strip.vertices.len());
    let ushort = |word: u32| {
        [
            (word & 0xFFFF) as f32 / 65535.0,
            (word >> 16) as f32 / 65535.0,
        ]
    };
    // Normals are well inside half's normal range: no subnormals here.
    let half = |word: u32| {
        let one = |bits: u32| {
            let (sign, exponent, mantissa) =
                ((bits >> 15) & 1, (bits >> 10) & 0x1F, bits & 0x3FF);
            let magnitude = if exponent == 0 && mantissa == 0 {
                0.0
            } else {
                (1.0 + mantissa as f32 / 1024.0) * 2f32.powi(exponent as i32 - 15)
            };
            if sign == 1 { -magnitude } else { magnitude }
        };
        [one(word & 0xFFFF), one(word >> 16)]
    };
    let [scale, offset] = model.position;
    for (words, vertex) in model.vertices.iter().zip(&strip.vertices) {
        let [x, y] = ushort(words[0]);
        let [z, _] = ushort(words[1]);
        let unpacked = [
            x * scale[0] + offset[0],
            y * scale[1] + offset[1],
            z * scale[2] + offset[2],
        ];
        let wanted = [vertex.position.x, vertex.position.y, vertex.position.z];
        for axis in 0..3 {
            let step = scale[axis] / 65535.0;
            assert!(
                (unpacked[axis] - wanted[axis]).abs() <= step,
                "{unpacked:?} {wanted:?}"
            );
        }
        let [u, v] = ushort(words[2]);
        let texcoord = [
            u * model.texcoord[0] + model.texcoord[2],
            v * model.texcoord[1] + model.texcoord[3],
        ];
        assert!((texcoord[0] - vertex.texcoord.x).abs() <= model.texcoord[0] / 65535.0);
        assert!((texcoord[1] - vertex.texcoord.y).abs() <= model.texcoord[1] / 65535.0);
        let [i, j] = half(words[3]);
        let [k, w] = half(words[4]);
        let normal = [vertex.normal.i, vertex.normal.j, vertex.normal.k];
        for (got, want) in [i, j, k].iter().zip(normal) {
            assert!((got - want).abs() < 1e-3, "{:?} {normal:?}", [i, j, k]);
        }
        assert_eq!(w, 0.0);
    }
}

/// The sprint pickup's icon (`particles.md` §5): no attachments (main
/// 0x40), depth fade alone among the runtime bits, a static frame, the
/// whole sprite, `add_src_times_srcalpha`, and the unit quad for every
/// custom set, as its bitmap has no tight bounds.
#[test]
fn the_equipment_icon_reads_its_draw() {
    let Some(source) = kit_source(GameId::Halo4) else {
        return;
    };
    let tag = load_referenced_tag_from_source(
        &source,
        "objects\\equipment\\sprint\\fx\\particles\\equipment_icon",
        "particle",
        *b"prt3",
    )
    .unwrap();
    let render = read_h4_particle_render(
        &crate::app::model_preview::load::TagReader::new(&source),
        tag.root(),
        None,
    )
    .unwrap();
    assert_eq!(render.flags, [0x40, DEPTH_FADE, STATIC_FRAME]);
    assert_eq!(render.material.blend_mode, MaterialAlphaBlendMode::AddSrcTimesSrcAlpha);
    assert_eq!(render.sprite, [-1.0, -1.0, 2.0, 2.0]);
    assert_eq!(render.sprites, vec![[0.0, 0.0, 1.0, 1.0]]);
    assert_eq!(render.custom_verts, [UNIT_QUAD; 5]);
    assert_eq!(render.billboard, 0);
    assert!(
        (render.edge_fade[0] - 2.291831).abs() < 1e-4,
        "{:?}",
        render.edge_fade
    );
    assert!(
        render
            .material
            .textures
            .iter()
            .any(|texture| texture.uniform == "basemapTexture" && texture.frames.len() == 1)
    );
    assert_eq!(render.appearance() & LIGHTMAP_LIT, 0);
}

/// Halo 4's frame: profiles placed along the direction from the offset a
/// spacing apart, each with its own place, and the overall state the
/// whole product of length and density, the LOD amount in state 6.
#[test]
fn a_halo_4_frame_places_its_profiles_and_fills_its_inputs() {
    let color = reading(Gen3VolumeInput::Percentile, 0.0, 1.0);
    let base = own_row(fixed(3.5), fixed(0.5), fixed(2.0), color);
    assert!(
        at(definition(true, fixed(1.0)))
            .h4_draw(None, None, &view(10.0), 0.5, 0.0)
            .is_none(),
        "not Halo 4's"
    );
    let volume = at(base);
    let draw = volume
        .h4_frame(3, None, None, &view(10.0), 0.5, 0.0)
        .expect("a frame");
    // 3.5 × 2 = 7 profiles, 0.5 apart.
    assert_eq!(draw.profiles, 7.0);
    assert_eq!(draw.distance, 0.5);
    assert_eq!(draw.states.len(), 7);
    assert_eq!(draw.appearance, 3.0);
    let x = |words: &[u32; 8]| f32::from_bits(words[0]);
    assert_eq!(x(&draw.states[0]), 0.5);
    assert_eq!(x(&draw.states[6]), 0.5 + 0.5 * 6.0);
    let place = |words: &[u32; 8]| f32::from_bits(words[3]);
    assert_eq!(place(&draw.states[0]), 0.0);
    assert_eq!(place(&draw.states[6]), 1.0);
    // The colour reads the place: red rises along the row.
    let red = |words: &[u32; 8]| (words[5] >> 16) & 0xFF;
    assert!(red(&draw.states[6]) > red(&draw.states[0]));
    assert_eq!(draw.inputs[0], 0.0, "the place is the profile's");
    assert_eq!(draw.inputs[6], 1.0, "no lod enabled: the full amount");
    assert_eq!(draw.inputs[7], 1.0, "no scale named: effect a is 1");
}

/// With `BLAM_TEST_H4EK`: Halo 4's volumes draw through their
/// material's `light_volume` pass and sort by its layer, with none of
/// Reach's map, disc or baked rows.
#[test]
fn kit_halo_4_volumes_draw_through_their_material() {
    let Some(source) = kit_source(GameId::Halo4) else {
        return;
    };
    let crate::core::source::TagSource::LooseFolder { root, .. } = &source else {
        unreachable!("a kit is a loose folder")
    };
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    let path = "objects\\vehicles\\covenant\\turrets\\plasma_turret\\fx\\tripod_light_volume";
    let tag =
        load_referenced_tag_from_source(&source, path, "light_volume_system", *b"ltvl").expect(path);
    let volume = read_definition(&reader, elements(tag.root(), "light_volumes")[0]).expect(path);
    let (material, _) = volume.effect_material.as_ref().expect("a material");
    let material = (**material)
        .of::<H4EffectMaterial>()
        .expect("Halo 4's material");
    // Its pass reflects the state buffer the wgpu volume draw fills
    // (`next::games::halo4::object_strips`, `StripKind::buffer`) and the
    // overall state it writes member by member. The control: a tracer's
    // buffer, which a volume's pass does not read, is not there.
    use blam_shade::hlsl::parse::TextureKind;
    let reads_buffer = |name: &str| material.pass.textures.iter().any(|(texture, kind)| texture == name && *kind == TextureKind::Bytes);
    assert!(reads_buffer("vs_light_volume_state_buffer"), "{:?}", material.pass.textures);
    assert!(!reads_buffer("vs_tracer_profile_state_buffer"), "control: {:?}", material.pass.textures);
    assert!(material.pass.uniforms.iter().any(|(uniform, _)| uniform == "vs_lightVolumeOverallState"), "{:?}", material.pass.uniforms);
    assert!(has_no_reach_parts(&volume));
    let draw = at(volume)
        .h4_draw(None, None, &view(2.0), 0.5, 0.0)
        .expect("it draws at rest");
    assert!(!draw.states.is_empty());
    // Every volume in the kit reads onto its material.
    let mut failures = Vec::new();
    let mut read = 0;
    for relative in tags_under(root, root, "light_volume_system") {
        let tag =
            load_referenced_tag_from_source(&source, &relative, "light_volume_system", *b"ltvl")
                .unwrap();
        for element in elements(tag.root(), "light_volumes") {
            match read_definition(&reader, element) {
                Some(volume) if volume.effect_material.is_some() => read += 1,
                _ => failures.push(relative.clone()),
            }
        }
    }
    eprintln!(
        "NOTE KIT {read} Halo 4 volumes read, {} failed: {failures:?}",
        failures.len()
    );
    assert!(failures.is_empty());
    assert!(read > 150, "volumes read: {read}");
}

