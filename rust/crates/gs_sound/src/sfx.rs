//! UI sounds and ambient music (Sfx in version 2). Everything is synthesized at startup (no audio files) and
//! played through a small low-latency mixer, so sounds can overlap and the music keeps playing underneath.
//! Every function is cheap and can be called from any thread.

use crate::mixer::Mixer;
use crate::synth;
use gs_core::LibraryData;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Snd {
    Move,
    Select,
    Back,
    Open,
    Close,
    Toggle,
    Bump,
    Launch,
    Startup,
    Toast,
}

impl Snd {
    /// Every sound, in the order of the C# enum.
    pub const ALL: [Snd; 10] =
        [Snd::Move, Snd::Select, Snd::Back, Snd::Open, Snd::Close, Snd::Toggle, Snd::Bump, Snd::Launch, Snd::Startup, Snd::Toast];

    /// The C# name ("Move", "Select", ...).
    pub fn name(self) -> &'static str {
        match self {
            Snd::Move => "Move",
            Snd::Select => "Select",
            Snd::Back => "Back",
            Snd::Open => "Open",
            Snd::Close => "Close",
            Snd::Toggle => "Toggle",
            Snd::Bump => "Bump",
            Snd::Launch => "Launch",
            Snd::Startup => "Startup",
            Snd::Toast => "Toast",
        }
    }
}

const RATE: i32 = 44100;
const MUSIC_LEVEL: f32 = 0.2;

static VOLUME: AtomicU32 = AtomicU32::new(0x3F00_0000); // 0.5f
static SOUNDS_ON: AtomicBool = AtomicBool::new(true);
static MUSIC_ON: AtomicBool = AtomicBool::new(true);
static ACTIVE: AtomicBool = AtomicBool::new(true);
static DUCKED: AtomicBool = AtomicBool::new(false);
static SUSPENDED: AtomicBool = AtomicBool::new(false);
static STARTUP_WANTED: AtomicBool = AtomicBool::new(false);
/// bumped by shutdown, so a start that is still building its sounds doesn't open the device afterwards
static GENERATION: AtomicU32 = AtomicU32::new(0);

static MIXER: Mutex<Option<Arc<Mixer>>> = Mutex::new(None);
type Bank = Arc<Vec<Arc<[f32]>>>;
static BANK: Mutex<Option<Bank>> = Mutex::new(None);

fn mixer() -> Option<Arc<Mixer>> {
    MIXER.lock().ok().and_then(|m| m.clone())
}

fn bank() -> Option<Bank> {
    BANK.lock().ok().and_then(|b| b.clone())
}

/// Memory used by the synthesized sounds (for the performance report).
pub fn bank_bytes() -> i64 {
    bank().map_or(0, |b| b.iter().map(|x| x.len() as i64 * 4).sum())
}

/// Opens the audio device and builds the sounds and music on a background thread (about 2 s of work; sounds
/// play as soon as the bank is ready, the music a little later). Returns at once.
pub fn start(sounds: bool, music: bool, play_startup: bool) {
    SOUNDS_ON.store(sounds, Ordering::SeqCst);
    MUSIC_ON.store(music, Ordering::SeqCst);
    STARTUP_WANTED.store(play_startup, Ordering::SeqCst);
    let generation = GENERATION.load(Ordering::SeqCst);
    let spawned = std::thread::Builder::new().name("gs_sound start".into()).spawn(move || {
        below_normal_priority();
        let m = Arc::new(Mixer::new(RATE));
        m.set_master(master_for(volume()));
        if !m.open() {
            return;
        }
        let b: Vec<Arc<[f32]>> = synth::build_bank(RATE).into_iter().map(Arc::from).collect();
        if let Ok(mut slot) = BANK.lock() {
            *slot = Some(Arc::new(b));
        }
        let old = {
            let Ok(mut slot) = MIXER.lock() else { return };
            if GENERATION.load(Ordering::SeqCst) != generation {
                // shut down while the sounds were being built
                drop(slot);
                m.close();
                return;
            }
            slot.replace(m.clone())
        };
        if let Some(old) = old {
            // started twice: the first mixer is closed instead of being left playing
            old.close();
        }
        if STARTUP_WANTED.load(Ordering::SeqCst) {
            play(Snd::Startup);
        }
        let amb = synth::ambient(RATE);
        m.set_ambient(Arc::from(amb));
        update_music();
    });
    if let Err(e) = spawned {
        gs_core::log::err("Sfx.Start", &e);
    }
}

fn below_normal_priority() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// `Sfx.Play(s)`: centred, full gain.
pub fn play(s: Snd) {
    play_with(s, 0.0, 1.0);
}

/// `Sfx.Play(s, pan)`
pub fn play_pan(s: Snd, pan: f32) {
    play_with(s, pan, 1.0);
}

/// `Sfx.Play(s, pan, gain)`. pan: -1 = left, 0 = centre, 1 = right.
pub fn play_with(s: Snd, pan: f32, gain: f32) {
    if !SOUNDS_ON.load(Ordering::SeqCst) {
        return;
    }
    let (Some(m), Some(b)) = (mixer(), bank()) else { return };
    if let Some(d) = b.get(s as usize) {
        m.play(d.clone(), pan, gain);
    }
}

/// 0..1 from the Settings volume.
pub fn volume() -> f32 {
    f32::from_bits(VOLUME.load(Ordering::SeqCst))
}

/// 0..1; 100% is still well below full scale so it never blasts.
pub fn set_volume(value: f32) {
    let v = if value.is_nan() { 0.0 } else { value.clamp(0.0, 1.0) };
    VOLUME.store(v.to_bits(), Ordering::SeqCst);
    if let Some(m) = mixer() {
        m.set_master(master_for(v));
    }
}

/// The volume from the library's SoundVolume (%), clamped to 0..100 as MainWindow did.
pub fn set_volume_percent(percent: i32) {
    set_volume(percent.clamp(0, 100) as f32 / 100f32);
}

/// What the main window did on opening: volume, then start with the startup chime.
pub fn start_from_library(lib: &LibraryData) {
    set_volume_percent(lib.sound_volume);
    start(!lib.sounds_off, !lib.music_off, true);
}

/// The Settings "Volume" entry cycles 20, 40, 60, 80, 100, 20... (MainWindow's arithmetic).
pub fn next_volume_step(current: i32) -> i32 {
    if current >= 100 {
        20
    } else {
        (current / 20 + 1) * 20
    }
}

fn master_for(v: f32) -> f32 {
    0.75f32 * v * v
}

pub fn sounds_on() -> bool {
    SOUNDS_ON.load(Ordering::SeqCst)
}
pub fn set_sounds_on(v: bool) {
    SOUNDS_ON.store(v, Ordering::SeqCst);
}
pub fn music_on() -> bool {
    MUSIC_ON.load(Ordering::SeqCst)
}
pub fn set_music_on(v: bool) {
    MUSIC_ON.store(v, Ordering::SeqCst);
    update_music();
}

/// The window is in front (music plays) or not (music fades away).
pub fn set_active(is_active: bool) {
    ACTIVE.store(is_active, Ordering::SeqCst);
    update_music();
}

/// Music gets quieter while a menu is open.
pub fn duck(d: bool) {
    DUCKED.store(d, Ordering::SeqCst);
    update_music();
}

/// Music stops while a game is starting / running.
pub fn suspend(s: bool) {
    SUSPENDED.store(s, Ordering::SeqCst);
    update_music();
}

fn update_music() {
    let Some(m) = mixer() else { return };
    let on = MUSIC_ON.load(Ordering::SeqCst) && ACTIVE.load(Ordering::SeqCst) && !SUSPENDED.load(Ordering::SeqCst);
    let target = if on { MUSIC_LEVEL * if DUCKED.load(Ordering::SeqCst) { 0.55f32 } else { 1f32 } } else { 0f32 };
    m.set_ambient_target(target);
}

/// Fades everything out quickly and closes the device (blocks about 150 ms). Call when the window closes.
pub fn shutdown() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let m = MIXER.lock().ok().and_then(|mut m| m.take());
    let Some(m) = m else { return };
    m.fade_out_quick();
    std::thread::sleep(Duration::from_millis(140));
    m.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_rules() {
        assert_eq!(master_for(0.6), 0.75f32 * 0.6 * 0.6);
        assert_eq!(next_volume_step(60), 80);
        assert_eq!(next_volume_step(100), 20);
        assert_eq!(next_volume_step(0), 20);
        assert_eq!(next_volume_step(50), 60);
        set_volume(2.0);
        assert_eq!(volume(), 1.0);
        set_volume_percent(-5);
        assert_eq!(volume(), 0.0);
        set_volume_percent(60);
        assert_eq!(volume(), 0.6f32);
        assert_eq!(Snd::ALL.iter().map(|s| *s as usize).collect::<Vec<_>>(), (0..10).collect::<Vec<_>>());
    }
}
