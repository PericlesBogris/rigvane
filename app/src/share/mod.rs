//! Send to PC: text, pictures and files to one paired PC on the same network.
//!
//! - `clip`: the Windows clipboard
//! - `crypto`: pairing and the encrypted connection
//! - `disk`: what Windows knows about files and folders
//! - `find`: finding the other PC on the network
//! - `incoming`, `outgoing`: the two ends of a transfer of files
//! - `names`: file names that come from the other PC
//! - `node`: the link between the two PCs, and everything that goes over it
//! - `wire`: the messages between the two

mod clip;
mod crypto;
mod disk;
mod find;
mod incoming;
mod names;
mod node;
mod outgoing;
mod wire;
