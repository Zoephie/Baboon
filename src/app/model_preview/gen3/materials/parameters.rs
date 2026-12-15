//! A render method's parameters (transforms, values, the externs it binds)
//! are the engine's (`render_methods::render_method_query`).

pub(in crate::app::model_preview) use blam_sim::render_methods::render_method_query::{
    gen3_extern_bitmap, gen3_extern_change_color, gen3_parameter_value, gen3_xform, unbound_xform,
};
