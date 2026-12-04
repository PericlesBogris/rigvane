//! VitalPane Sensor: reads the CPU temperature through PawnIO.

pub mod location;
pub use location::*;
pub mod sampler;
pub use sampler::*;

#[cfg(windows)]
pub mod cpu;
#[cfg(windows)]
pub mod engine;
#[cfg(windows)]
pub mod pawnio;
#[cfg(windows)]
pub mod pci_mutex;
#[cfg(windows)]
pub mod pipe;
#[cfg(windows)]
pub mod service;
