//! Send to PC: text, pictures and files to one paired PC on the same network.
//!
//! - `crypto`: pairing and the encrypted connection
//! - `disk`: what Windows knows about files and folders
//! - `find`: finding the other PC on the network
//! - `incoming`, `outgoing`: the two ends of a transfer of files
//! - `names`: file names that come from the other PC
//! - `wire`: the messages between the two

mod crypto;
mod disk;
mod find;
mod incoming;
mod names;
mod outgoing;
mod wire;
