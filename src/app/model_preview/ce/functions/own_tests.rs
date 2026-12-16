//! Tests of `crate::app::model_preview::ce::functions` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_tags::{TagFieldData, TagFile, TagStruct};
#[allow(unused_imports)]
use blam_tags::math::color_math::hsv_interpolate;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::game::game_time::TICKS_PER_SECOND;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::ChangeColors;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::ChangePermutation;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_options_halo1::CeOption;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_options_halo1::PeriodicFunction;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_options_halo1::TransitionFunction;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_options_halo1::ce_options;
#[allow(unused_imports)]
use blam_sim::math::periodic_functions_halo1::periodic_evaluate;
#[allow(unused_imports)]
use blam_sim::math::function_definitions_halo1::transition_evaluate;

#[allow(unused_imports)]
use blam_sim::objects::object_functions::object_functions_halo1::*;
use crate::app::model_preview::harness::kit::kit_source;
use crate::app::export::load_referenced_tag_from_source;
use crate::core::game::GameId;

/// With `BLAM_TEST_HCEEK`: a function's `invert` is read by the option's
/// name as shown, though the tag stores it as `invert#…`. Matched raw, it
/// never read, and 17 of the kit's functions lost their inversion.
#[test]
fn kit_functions_read_their_invert_flag() {
    let Some(source) = kit_source(GameId::HaloCe) else {
        return;
    };
    let tag = load_referenced_tag_from_source(
        &source,
        "weapons\\plasma rifle\\plasma rifle",
        "weapon",
        *b"weap",
    )
    .unwrap();
    let functions = read_ce_object_functions(&tag).unwrap();
    assert!(
        functions.functions.iter().any(|function| function.invert),
        "the plasma rifle inverts a function"
    );
    assert!(functions.functions.iter().any(|function| !function.invert));
}

/// With `BLAM_TEST_HCEEK`: real objects at rest, by what their tags say.
#[test]
fn kit_objects_rest_where_their_inputs_put_them() {
    let Some(source) = kit_source(GameId::HaloCe) else {
        return;
    };
    let biped = |path: &str| {
        let tag = load_referenced_tag_from_source(&source, path, "biped", *b"bipd").unwrap();
        read_ce_object_functions(&tag).unwrap()
    };
    let rest = |objects: &CeObjectFunctions, time| objects.outputs(&objects.inputs, time);
    let tag = load_referenced_tag_from_source(
        &source,
        "characters\\cyborg\\cyborg",
        "biped",
        *b"bipd",
    )
    .unwrap();
    // Only the shield hit reads an output, the second, off one input.
    let chief = read_ce_object_functions(&tag).unwrap();
    assert_eq!(
        chief.inputs_reaching([false, true, false, false]),
        [true, false, false, false]
    );
    let (group, path) = read_ce_modifier_shader(&tag).unwrap();
    assert_eq!(group, u32::from_be_bytes(*b"spla"));
    assert!(path.ends_with("shield hit"), "{path}");
    // `recent shield damage` drives the glow a shield hit's plasma reads.
    let cyborg = biped("characters\\cyborg\\cyborg");
    assert_eq!(rest(&cyborg, 1.0)[1], 0.0);
    assert_eq!(
        cyborg.input_names[0].as_deref(),
        Some("recent shield damage")
    );
    assert_eq!(cyborg.functions[1].usage, "shield glow source");
    // `transition_function_evaluate` reads 1.0 from its table's entry
    // 1022, a byte short of full.
    assert!((cyborg.outputs(&[1.0, 1.0, 0.0, 0.0], 1.0)[1] - 254.0 / 255.0).abs() < 1e-6);
    assert_eq!(rest(&biped("characters\\elite\\elite"), 1.0)[0], 0.0);
    // The sentinel's last function runs off `alive`.
    assert_eq!(rest(&biped("characters\\sentinel\\sentinel"), 1.0)[3], 1.0);
    // The monitor's idle animation has no input to hold it still.
    let monitor = biped("characters\\monitor\\monitor");
    assert!(monitor.move_at_rest());
    assert_ne!(rest(&monitor, 1.0)[2], rest(&monitor, 2.0)[2]);
}
