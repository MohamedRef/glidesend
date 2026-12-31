//! GlideSend Lab: the sharing protocols of phones and speakers, tried side by side on a computer.
//!
//! - Quick Share (`quickshare`): written here from NearDrop's public-domain protocol notes.
//! - LocalSend: GlideSend's own engine (`glidesend-core`).
//! - AirDrop: the Mac's own, through the system's sharing service (`airdrop`).
//! - AirPlay: sound to speakers that take the first, unencrypted AirPlay (`airplay`).

pub mod airdrop;
pub mod airplay;
pub mod engine;
pub mod event;
pub mod quickshare;
