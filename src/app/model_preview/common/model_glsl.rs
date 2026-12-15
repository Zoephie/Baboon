//! The main model program's GLSL: its two sources for each dialect, and the
//! vertex declarations every model stage shares.

use crate::app::model_preview::common::glsl::fill;

/// GPU skinning bone budget: three vec4 uniform rows per bone. Halo node
/// indices are bytes, so 256 covers every skeleton any graph can address
/// (Reach's halsey alone has 163 nodes; the old budget of 96 silently
/// refused her animations). 768 vec4 rows sit well inside desktop uniform
/// limits — the practical floor is 1024 vec4.
pub(in crate::app) const MAX_PREVIEW_BONES: usize = 256;

/// The vertex declarations and helpers every model stage shares: all of the
/// modern source before its `main`.
pub(in crate::app::model_preview) fn model_vertex_prelude(version_declaration: &str) -> String {
    let (vertex, _) = model_shader_sources(version_declaration, true, "");
    vertex
        .split("void main()")
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// Build the two GLSL sources.
///
/// Split out of `RenderCore::new` so the shaders can be checked
/// without a GL context: a compile failure here disables the whole preview
/// and the only signal is a line on stderr, which no test would see.
pub(in crate::app::model_preview) fn model_shader_sources(
    version_declaration: &str,
    modern: bool,
    precision: &str,
) -> (String, String) {
    let (attribute, varying_out, varying_in, fragment_output, output_name, sample) = if modern {
        (
            "in",
            "out",
            "in",
            "out vec4 out_color;",
            "out_color",
            "texture",
        )
    } else {
        (
            "attribute",
            "varying",
            "varying",
            "",
            "gl_FragColor",
            "texture2D",
        )
    };
    // Position and normal are required; the rest are read only on the
    // shaded path and a driver may drop them from an unused program.
    let bone_rows = MAX_PREVIEW_BONES * 3;
    let vertex_source = fill(
        include_str!("shaders/model.vert"),
        &[
            ("version", &version_declaration),
            ("precision", &precision),
            ("attribute", &attribute),
            ("bone_rows", &bone_rows),
            ("varying_out", &varying_out),
        ],
    );
    // The lighting rig is the one this preview has always used — a key, a
    // fill, a rim and an overhead term, all in view space so they follow the
    // camera. It moved from the vertex shader to here so a normal map has
    // something to perturb: per-vertex lighting would sample the map and
    // then throw the result away between vertices.
    let fragment_source = fill(
        include_str!("shaders/model.frag"),
        &[
            ("version", &version_declaration),
            ("precision", &precision),
            ("varying_in", &varying_in),
            ("fragment_output", &fragment_output),
            ("sample", &sample),
            ("output_name", &output_name),
        ],
    );

    (vertex_source, fragment_source)
}
