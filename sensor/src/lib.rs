//! VitalPane Sensor: reads the CPU temperature through PawnIO.

pub mod activity;
pub mod files;
pub mod location;
pub use location::*;
pub mod sampler;
pub use sampler::*;
pub use vitalpane_proto::cpu::{decode_family_model, is_supported};

#[cfg(windows)]
pub mod engine;
#[cfg(windows)]
pub mod etw;
#[cfg(windows)]
pub mod pawnio;
pub mod pawnio_setup;
#[cfg(windows)]
pub mod pci_mutex;
#[cfg(windows)]
pub mod pipe;
#[cfg(windows)]
pub mod service;
