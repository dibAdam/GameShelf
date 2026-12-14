//! Trailer previews: downloading Steam's trailers into the cache version 2 uses (`trailers`, from Trailers.cs)
//! and playing them in a loop (`player`, new: version 2 used WPF's MediaElement).

mod mp4;
pub mod player;
pub mod trailers;

pub use player::{live_threads, Frame, Options, Player, Stats, Waker};
pub use trailers::TrailerFiles;
