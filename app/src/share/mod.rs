//! Send to PC: text, pictures and files to one paired PC on the same network.
//!
//! - `crypto`: pairing and the encrypted connection
//! - `names`: file names that come from the other PC
//! - `wire`: the messages between the two

mod crypto;
mod names;
mod wire;
