//! ODST on the wgpu renderer (Phase 3), as differences from Halo 3: ODST
//! draws through the Halo 3 frame, materials and layers
//! (`next::games::halo3`, called, never changed), and adds
//!
//! - [`shaders`]: the `stipple` entry (ODST's entry point 18), translated
//!   through the gen3 translator beside Halo 3's passes;
//! - [`stipple`]: the instance fade's pre-pass and stencil modes 21–23, a
//!   material wrapper that answers them, and the frame's fade stages;
//! - [`objects`]: ODST's 15 object types (arg device at 4) and VISR's classes;
//! - [`camera_fx`]: the vision mode's camera fx overlay as a fifth source,
//!   and no palette bloom override;
//! - [`visr`]: the vision mode's settings, constants and composite;
//! - [`frame`]: the ODST level frame (Halo 3's with the above).
//!
//! Externs are resolved by name everywhere already (blam-tags reads
//! `source extern` by its stored option name); `shaders`' kit test proves
//! it for every ODST option.

pub mod camera_fx;
pub mod frame;
pub mod object_frame;
pub mod objects;
pub mod shaders;
pub mod stipple;
pub mod visr;
