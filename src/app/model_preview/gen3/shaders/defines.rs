//! The preprocessor defines a pass compiles with for each chosen option (the
//! base set is blam-shade's `shader_define_gen3::base_defines`).

use super::definition::Gen3Definition;

/// `sub_140C589E0`: each category's function, as its option's. Reach's
/// `build_options_macro` (0x141171D10) also takes no option at all, which
/// writes no function and no choice but still names every option.
pub(super) fn option_defines(
    definition: &Gen3Definition,
    options: &[Option<usize>],
) -> Vec<(String, String)> {
    let mut defines = Vec::new();
    for (index, category) in definition.categories.iter().enumerate() {
        let chosen = options.get(index).copied().unwrap_or(Some(0));
        let chosen = chosen.map(|chosen| chosen.min(category.options.len().saturating_sub(1)));
        let option = chosen.and_then(|chosen| category.options.get(chosen));
        if option.is_none() && !(chosen.is_none() && definition.automatic_macros) {
            continue;
        }
        for (name, value) in [
            (
                &category.vertex_function,
                option.and_then(|option| option.vertex_function.as_ref()),
            ),
            (
                &category.pixel_function,
                option.and_then(|option| option.pixel_function.as_ref()),
            ),
        ] {
            if let (Some(name), Some(value)) = (name, value) {
                defines.push((name.clone(), value.clone()));
            }
        }
        if definition.automatic_macros {
            let prefix = format!("category_{}", category.name);
            if let Some(option) = option {
                defines.push((prefix.clone(), format!("{prefix}_option_{}", option.name)));
            }
            for (index, option) in category.options.iter().enumerate() {
                defines.push((
                    format!("{prefix}_option_{}", option.name),
                    index.to_string(),
                ));
            }
        }
    }
    defines
}
