//! Send to PC: text, pictures and files to one paired PC on the same network.
//!
//! - `crypto`: pairing and the encrypted connection
//! - `find`: finding the other PC on the network
//! - `names`: file names that come from the other PC
//! - `wire`: the messages between the two

mod crypto;
mod find;
mod names;
mod wire;
