//! Halo 4 tracers against the kit (`BLAM_TEST_H4EK`): they need Baboon's kit
//! harness and the material resolve, so they stay here; the pure tests are the
//! engine's (`blam_sim::effects::tracers_halo4`, `blam_render::gpu_particle::tracer_gpu_halo4`).

use blam_sim::effects::effects::EffectTimes;
use blam_sim::effects::tracer_properties_halo4::ORIGIN_FADED;
use blam_sim::effects::tracers_halo4::{H4TracerAt, TracerLod, TracerPath, read_tracer};
use blam_sim::math::random_math::indexed_seeds;
use blam_sim::render::render_view::{PartFollow, PlacementTurn};
use blam_sim::tag_files::tag_fields::{elements, has_flag};
use blam_render::gpu_particle::tracer_gpu_halo4::{H4TracerDraws as _, H4TracerMaterial as _};
use crate::app::export::load_referenced_tag_from_source;
use crate::app::model_preview::harness::kit::{kit_source, tags_under};
use crate::core::game::GameId;
use std::sync::Arc;

/// With `BLAM_TEST_H4EK`: the beam hole's tracer reads, draws its
/// profiles from one marker to the other, and the kit's point-to-point
/// systems all read onto their materials.
#[test]
fn kit_halo_4_tracers_read_and_run_between_their_markers() {
    let Some(source) = kit_source(GameId::Halo4) else {
        return;
    };
    let crate::core::source::TagSource::LooseFolder { root, .. } = &source else {
        unreachable!("a kit is a loose folder")
    };
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    let path = "environments\\solo\\m90_sacrifice\\fx\\beams\\parts\\beam_beamhole";
    let tag = load_referenced_tag_from_source(&source, path, "tracer_system", *b"trac").expect(path);
    let element = elements(tag.root(), "tracers")[0];
    let tracer = read_tracer(&reader, element, &|material: &blam_tags::material::Material| blam_render::render_methods::render_method_submit_halo4::resolve_h4_effect_material(&reader, material, "tracer").map(|resolved| Box::new(resolved) as Box<dyn blam_sim::tag_files::extension::Extension>)).expect("its tracer");
    // Its pass reflects the profile buffer the wgpu tracer draw fills
    // (`next::games::halo4::object_tracers`, `draw_storage`). The control: a
    // light volume's buffer, which a tracer's pass does not read, is not there.
    let reads_buffer = |name: &str| {
        tracer.h4_material().pass.textures.iter().any(|(texture, kind)| texture == name && *kind == blam_shade::hlsl::parse::TextureKind::Bytes)
    };
    assert!(reads_buffer("vs_tracer_profile_state_buffer"), "{:?}", tracer.h4_material().pass.textures);
    assert!(!reads_buffer("vs_light_volume_state_buffer"), "control: {:?}", tracer.h4_material().pass.textures);
    assert!(
        tracer.tracer.appearance & ORIGIN_FADED != 0,
        "the beam hole fades from its origin"
    );
    let at = H4TracerAt {
        object: 0,
        start: (usize::MAX, [0.0; 3]),
        path: TracerPath::PointToPoint {
            end: (usize::MAX, [0.0, 0.0, 4.0], PartFollow::Turned),
        },
        only_under: None,
        scale_by: String::new(),
        secondary_by: String::new(),
        seeds: indexed_seeds(0),
        times: Arc::new(EffectTimes::read_nothing()),
        event: 0,
        lod: TracerLod::read(tag.root()),
        definition: Arc::new(tracer),
        follow: PartFollow::Turned,
    };
    // The shared placement rule (`PartFollow::placed_by`) on a placement
    // turned to (−y, −x, −z): a tracer whose ends turn with their object is
    // left as it is (the control); one whose far end is at a world vector,
    // Halo 4's (`build_gravity_effect_vectors`, MCC sapien 0x140645570: the
    // frame set in the world), has that end taken back through the turn, so
    // the placement lands it 4 above, not below.
    let turn = PlacementTurn::of(&[0.0, -1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 10.0, 20.0, 30.0]);
    assert!(at.placed_by(&turn).is_none(), "the control: both ends turn with the object");
    let up = PartFollow::Vector { direction: [0.0, 0.0, 1.0], up_in_world: true };
    let on_vector = H4TracerAt { path: TracerPath::PointToPoint { end: (usize::MAX, [0.0, 0.0, 4.0], up) }, ..at.clone() };
    let placed = on_vector.placed_by(&turn).expect("its far end is placed");
    assert_eq!(placed.path, TracerPath::PointToPoint { end: (usize::MAX, [0.0, 0.0, -4.0], up) });
    assert_eq!(placed.start, at.start, "its start turns with the object");
    let draw = at
        .draw(None, None, [10.0, 0.0, 0.0], 1.0, 0.0)
        .expect("it draws");
    assert!(draw.states.len() >= 2);
    assert_eq!(draw.direction, [0.0, 0.0, 1.0]);
    let z = |words: &[u32; 16]| f32::from_bits(words[2]);
    let last = draw.states.last().unwrap();
    assert!(
        z(last) > z(&draw.states[0]),
        "the profiles run toward the end"
    );
    assert!(
        draw.capped_length <= 4.0 + 1e-4,
        "held to the gap: {}",
        draw.capped_length
    );
    // Every point-to-point tracer in the kit reads onto its material.
    let (mut read, mut disabled, mut failures) = (0, 0, Vec::new());
    for relative in tags_under(root, root, "tracer_system") {
        let tag =
            load_referenced_tag_from_source(&source, &relative, "tracer_system", *b"trac").unwrap();
        if !has_flag(tag.root(), "tracer system flags", "point-to-point") {
            continue;
        }
        for element in elements(tag.root(), "tracers") {
            // The postprocess deletes these.
            if has_flag(element, "flags", "disabled for debugging") {
                disabled += 1;
                continue;
            }
            match read_tracer(&reader, element, &|material: &blam_tags::material::Material| blam_render::render_methods::render_method_submit_halo4::resolve_h4_effect_material(&reader, material, "tracer").map(|resolved| Box::new(resolved) as Box<dyn blam_sim::tag_files::extension::Extension>)) {
                Some(_) => read += 1,
                None => failures.push(relative.clone()),
            }
        }
    }
    eprintln!(
        "NOTE KIT {read} point-to-point tracers read, {disabled} disabled, {} failed: {failures:?}",
        failures.len()
    );
    assert!(failures.is_empty());
    assert!(read > 100, "tracers read: {read}");
}
