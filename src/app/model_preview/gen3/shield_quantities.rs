//! What a gen3 shield impact reads of its object: whether it shows, its
//! damage and overshield quantities, and its bounding sphere.

use blam_sim::render_methods::render_method_types::Gen3ObjectShield;

/// The object function values behind the shield's two quantities.
pub(in crate::app::model_preview) const SHIELD_DAMAGE: &str = "current_shield_damage";

pub(in crate::app::model_preview) const OVERSHIELD: &str = "object_overshield_amount";

/// The shield damage and overshield bytes `render_object_get_object_values`
/// (halo3.dll 0x1805757F0; Ares `visibility/visibility_render_objects.cpp`
/// 485-509) keeps for a render: the damage clamped to a fraction, and
/// `compress_overshield_amount`'s fifth of the overshield (`render_interface.inl`
/// 22-29), each times 255 and truncated. Only a unit (`_object_mask_unit`:
/// biped, vehicle, giant) keeps them; any other object's are 0.
fn shield_bytes(
    values: Option<&blam_sim::objects::object_functions::FunctionValues>,
    object: Option<&Gen3ObjectShield>,
) -> [u8; 2] {
    if object.is_some_and(|object| !object.unit) {
        return [0, 0];
    }
    let reading = |name| {
        values
            .and_then(|values| values.get(name))
            .copied()
            .unwrap_or(0.0)
    };
    let byte = |fraction: f32| (fraction.clamp(0.0, 1.0) * 255.0) as u8;
    [byte(reading(SHIELD_DAMAGE)), byte(reading(OVERSHIELD) / 5.0)]
}

/// Whether the shield is showing, whose plasma scrolls with game time, as
/// `submit_object_hierarchy_for_special_traits_recursive` (Ares
/// `render_objects.cpp` 790-793, 919-922) submits it: damage on an object
/// whose own model has `has shield impact effect`, or any overshield. With no
/// `object` rule (a game that does not gate per object), either byte.
pub(in crate::app::model_preview) fn gen3_shield_showing(
    values: Option<&blam_sim::objects::object_functions::FunctionValues>,
    object: Option<&Gen3ObjectShield>,
) -> bool {
    let [damage, overshield] = shield_bytes(values, object);
    match object {
        Some(object) => (object.impact_effect && damage > 0) || overshield > 0,
        None => damage > 0 || overshield > 0,
    }
}

/// Object `object`'s entry of `shields`; one the load kept none of is no
/// unit, and shows no shield.
pub(in crate::app::model_preview) fn object_shield_of(
    shields: &[Gen3ObjectShield],
    object: u8,
) -> &Gen3ObjectShield {
    static NO_SHIELD: Gen3ObjectShield = Gen3ObjectShield {
        object: 0,
        unit: false,
        impact_effect: false,
        settings: None,
        bound: None,
    };
    shields
        .iter()
        .find(|shield| shield.object == object)
        .unwrap_or(&NO_SHIELD)
}

/// Object `object`'s `bound_sphere` (center and radius) where `bones` pose
/// it, as `render_shield_impact_mesh_part` hands the shield impact its own
/// object's sphere (Ares `render/render_objects.cpp` 1320,
/// `visibility_render_objects.cpp` 513-516). An object's sphere grows to hold
/// every object attached under it (`object_compute_bounding_sphere_recursive`,
/// Ares `objects/objects.cpp` 9696-9712); the preview's attached objects all
/// hang under the opened one, object 0. None when the object has no sphere.
pub(in crate::app::model_preview) fn gen3_bound_sphere(
    shields: &[Gen3ObjectShield],
    object: u8,
    bones: Option<&[[f32; 4]]>,
) -> Option<[f32; 4]> {
    let posed = |shield: &Gen3ObjectShield| {
        let bound = shield.bound?;
        let center = blam_sim::render::render_view::posed_on(
            bound.node,
            bound.center,
            [1.0, 0.0, 0.0],
            bones,
        )
        .0;
        Some((center, bound.radius))
    };
    let (center, mut radius) = shields
        .iter()
        .find(|shield| shield.object == object)
        .and_then(posed)?;
    if object == 0 {
        for (child, child_radius) in shields
            .iter()
            .filter(|shield| shield.object != 0)
            .filter_map(posed)
        {
            let distance = (0..3)
                .map(|axis| (child[axis] - center[axis]).powi(2))
                .sum::<f32>()
                .sqrt();
            radius = radius.max(distance + child_radius);
        }
    }
    Some([center[0], center[1], center[2], radius])
}

/// `shield_dynamic_quantities`, as `render_shield_impact_mesh_part` (halo3.dll
/// 0x1806E43C0; Ares `render/render_objects.cpp` 1314-1318) sets it: game
/// time, the damage byte over 255 (`decompress_shield_damage`), and the
/// overshield byte times 5/255.
pub(in crate::app::model_preview) fn gen3_shield_quantities(
    time: f32,
    values: Option<&blam_sim::objects::object_functions::FunctionValues>,
    object: Option<&Gen3ObjectShield>,
) -> [f32; 4] {
    let [damage, overshield] = shield_bytes(values, object);
    [
        time,
        f32::from(damage) / 255.0,
        f32::from(overshield) * 5.0 / 255.0,
        0.0,
    ]
}
