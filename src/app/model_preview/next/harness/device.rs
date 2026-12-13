//! A windowless [`Gpu`](crate::app::model_preview::next::gpu::Gpu) for tests,
//! one per test thread or shared. Owned by B-1.
//!
//! One device is shared by every test in the binary: the first costs 13–17
//! ms, and 8 threads sharing one device read back the same hashes as 8
//! devices (research 3 section 6). Error scopes are per thread, so tests
//! running at once don't catch each other's errors.

use std::sync::OnceLock;

use crate::app::model_preview::next::gpu::Gpu;

static GPU: OnceLock<Option<Gpu>> = OnceLock::new();

/// The shared windowless device, or `None` (printed) when this machine has
/// no adapter.
pub fn gpu() -> Option<&'static Gpu> {
    GPU.get_or_init(|| match Gpu::windowless() {
        Ok(gpu) => {
            eprintln!(
                "windowless adapter: {} ({:?}, {:?}), key {}",
                gpu.info.name,
                gpu.info.backend,
                gpu.info.device_type,
                gpu.adapter_key()
            );
            Some(gpu)
        }
        Err(error) => {
            eprintln!("no windowless adapter: {error}");
            None
        }
    })
    .as_ref()
}

/// The shared device for test `name`, or `None` after printing that it
/// skipped.
pub fn gpu_for(name: &str) -> Option<&'static Gpu> {
    // GL-P2's toggle: `BABOON_P2_OLD_TEXTURE_WAIT` gives this test's thread
    // POP-IN's old texture wait (`executor::OLD_TEXTURE_WAIT`).
    if std::env::var_os("BABOON_P2_OLD_TEXTURE_WAIT").is_some() {
        crate::app::model_preview::next::stages::executor::OLD_TEXTURE_WAIT.set(true);
    }
    let gpu = gpu();
    if gpu.is_none() {
        eprintln!("{name}: skipped, no adapter");
    }
    gpu
}
