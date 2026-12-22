//! # Kerosene Multi
//!
//! Multiplayer for America on ViceHook: every player runs this mod, is the only
//! authority on their own ped, and the ROCKNITE nodes relay the state packets
//! between the members of a lobby. There is no host and no server of ours.
//!
//! The crate is two halves that never block each other:
//!
//! * [`net`] runs on a thread of its own: node list, WebSocket, lobby, relay,
//!   reconnection. It needs a TLS stack and the system clock, nothing else.
//! * [`game`] runs inside the game's script fiber (ViceHook), reads the local
//!   player, draws the remote ones, and writes what it sees into [`share`].
//!
//! [`netio`] and [`ws`] are the network plumbing (`native-tls` plus a small
//! WebSocket client), [`proto`] is the ROCKNITE protocol, [`config`] the
//! `Multi/settings.ini` file, [`live`] the settings, status and lobby-list files
//! LinkoArts' F10 menu and launcher share with the mod, [`control`] the orders
//! F10 leaves in `Multi/command.ini`, [`entities`] the neighbourhood the host
//! replicates, and [`model`] the game's model keys.

pub mod account;
pub mod admin;
pub mod chat;
pub mod config;
pub mod control;
pub mod entities;
pub mod glide;
pub mod downed;
pub mod legs;
pub mod live;
pub mod model;
pub mod money;
pub mod net;
pub mod netio;
pub mod outfit;
pub mod preview;
pub mod shape;
pub mod shop;
pub mod face;
pub mod fight;
pub mod proto;
pub mod share;
pub mod pack;
pub mod rp;
pub mod traffic;
pub mod rpcity;
pub mod rpranks;
pub mod places;
pub mod entry;
pub mod keys;
pub mod npcs;
pub mod indoors;
pub mod veil;
pub mod cover;
pub mod fire;
pub mod rppanel;
pub mod rpstart;
/// LinkoArts: the RP editor's figure, height and proportions.
pub mod editor_body;
pub mod rpems;
pub mod rpbiz;
pub mod depts;
pub mod saves;
pub mod modules;
pub mod looks;
pub mod peer_looks;
// LinkoArts: the RP's emotes (`emotes.rs`).
pub mod emotes;
pub mod lead;
pub mod story;
pub mod lookbook;
pub mod perks;
pub mod pockets;
pub mod progress;
pub mod street;
pub mod sync;
pub mod talking;
pub mod unload;
pub mod dressing;
pub mod uniform;
pub mod halls;
pub mod garage;
pub mod nitro;
pub mod police;
pub mod cuffs;
pub mod lawpass;
pub mod crime;
pub mod jobs;
pub mod radio;
pub mod voice;
#[cfg(windows)]
mod voice_io;
pub mod voice_net;
pub mod ws;

#[cfg(windows)]
mod addon;
#[cfg(windows)]
mod game;

/// The version the nodes see in `hello`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The tag GitHub Actions built this from (`v1.1.1-linkoarts.6`); empty for a local build.
const BUILT_FROM: &str = match option_env!("GITHUB_REF_NAME") {
    Some(tag) => tag,
    None => "",
};

/// LinkoArts' release of the mod (6 for `v1.1.1-linkoarts.6`), 0 for a build from no such tag:
/// told to the server in `hello`, which may turn away releases older than the one it asks for.
pub fn linkoarts_release() -> u32 {
    release_of(BUILT_FROM)
}

fn release_of(tag: &str) -> u32 {
    tag.rsplit_once("-linkoarts.").and_then(|(_, n)| n.parse().ok()).unwrap_or(0)
}

#[cfg(test)]
mod release_tests {
    #[test]
    fn the_release_comes_from_the_tag() {
        assert_eq!(super::release_of("v1.1.1-linkoarts.6"), 6);
        assert_eq!(super::release_of("linkoarts"), 0);
        assert_eq!(super::release_of(""), 0);
    }
}

#[cfg(windows)]
#[unsafe(no_mangle)]
pub extern "system" fn DllMain(module: *mut core::ffi::c_void, reason: u32, _reserved: *mut core::ffi::c_void) -> i32 {
    // Nothing is done under the loader lock: the thread does the work, and the
    // fiber is unregistered before this code can be unmapped.
    match reason {
        // DLL_PROCESS_ATTACH. LinkoArts: pinned and numbered first (`unload`): a hot reload
        // never unmaps this code, and the copy it loads retires this one.
        1 => {
            unload::claim();
            game::start(module)
        }
        0 => game::stop(module),   // DLL_PROCESS_DETACH
        _ => {}
    }
    1
}
