//! Halo 2 MCC's compiled shaders (DXBC, shader model 5), read from the
//! user's own editing-kit executables and translated to WGSL while Baboon
//! runs (docs/scenario-preview-research/6-h2-dxbc-runtime.md).
//!
//! Halo 2 MCC ships about 26 of the pixel shaders a level preview needs
//! (fog, bloom, gamma, decals, lens flares, weather, widgets) only as
//! compiled blobs, with no kit source. Nothing derived from them is shipped:
//! the blobs are found in the kit's executables at run time, identified by
//! their container checksum against a manifest of hashes and role names
//! ([`manifest`]), and translated on demand.
//!
//! - [`container`]: the container, its checksum and chunks.
//! - [`reflect`]: `RDEF` reflection and the signatures; constants packed by
//!   name.
//! - [`bytecode`]: the shader model 4/5 decoder (the 25 opcodes in use;
//!   everything else refused by number).
//! - [`wgsl`]: the WGSL emitter and the bindings it uses.
//! - [`manifest`]: the 51 known blobs and their roles; structural matching
//!   for an unknown checksum.
//! - [`scan`]: finding the blobs in the kit's executables, cached by file
//!   size and modification time.
//!
//! The translator is dependency-free text generation: it builds with and
//! without the `wgpu-preview` feature. naga validates its output in the
//! tests (a dev-dependency); the GPU comparison tests run only with
//! `wgpu-preview`, which brings wgpu.

// Nothing consumes the translator until the Halo 2 renderer binds it, so its
// items and the re-exports below go unused outside the tests; remove this
// once a caller exists.
#![allow(dead_code, unused_imports)]

pub mod bytecode;
pub mod container;
pub mod manifest;
pub mod reflect;
pub mod scan;
pub mod wgsl;

#[cfg(test)]
mod formulas;
#[cfg(all(test, feature = "wgpu-preview"))]
mod gpu_tests;
#[cfg(test)]
mod interp;
#[cfg(test)]
mod tests;

use std::fmt;

pub use bytecode::{Program, Stage};
pub use container::Checksum;
pub use manifest::{Match, Role};
pub use reflect::{Reflection, SignatureElement};
pub use scan::Library;
pub use wgsl::{Bindings, Translation};

/// Why a blob could not be read or translated. The message names the part
/// that failed (an opcode number, a chunk, a declaration).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(String);

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// Everything the translator needs from one container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shader {
    pub checksum: Checksum,
    pub reflection: Reflection,
    pub inputs: Vec<SignatureElement>,
    pub outputs: Vec<SignatureElement>,
    pub program: Program,
}

impl Shader {
    /// Parse one verified container.
    pub fn parse(blob: &[u8]) -> Result<Self, Error> {
        let container = container::Container::parse(blob)?;
        let reflection = match container.chunk(*b"RDEF") {
            Some(chunk) => reflect::parse_rdef(chunk)?,
            None => Reflection::default(),
        };
        let inputs = container.chunk(*b"ISGN").map(reflect::parse_signature).transpose()?.unwrap_or_default();
        let outputs = container.chunk(*b"OSGN").map(reflect::parse_signature).transpose()?.unwrap_or_default();
        let code = container
            .chunk(*b"SHEX")
            .or_else(|| container.chunk(*b"SHDR"))
            .ok_or_else(|| Error::new("container has no SHEX or SHDR chunk"))?;
        Ok(Self { checksum: container.checksum, reflection, inputs, outputs, program: bytecode::parse_program(code)? })
    }

    /// The WGSL for this shader with `bindings`.
    pub fn translate(&self, bindings: &Bindings) -> Result<Translation, Error> {
        wgsl::translate(self, bindings)
    }
}
