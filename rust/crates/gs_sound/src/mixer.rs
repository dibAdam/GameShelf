//! A small low-latency stereo mixer on waveOut (Mixer in version 2): up to 14 overlapping sounds plus an
//! ambient loop that fades in and out. 44.1 kHz, 16-bit, four buffers of 600 frames (about 54 ms queued).
//! After a second of silence it stops feeding the sound card until something plays again.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::{
    waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader, waveOutWrite,
    CALLBACK_EVENT, HWAVEOUT, WAVEFORMATEX, WAVEHDR, WAVE_MAPPER,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentThread, SetEvent, SetThreadPriority, WaitForSingleObject, INFINITE,
    THREAD_PRIORITY_HIGHEST,
};

const FRAMES: usize = 600;
const NUM_BUF: usize = 4;
const MAX_VOICES: usize = 14;
const HDR_SIZE: u32 = std::mem::size_of::<WAVEHDR>() as u32;

struct Voice {
    data: Arc<[f32]>,
    pos: usize,
    l: f32,
    r: f32,
}

/// A float that can be shared between threads (C#'s `volatile float`).
struct AtomicF32(AtomicU32);
impl AtomicF32 {
    const fn new(v: f32) -> Self {
        AtomicF32(AtomicU32::new(v.to_bits()))
    }
    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
    fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed)
    }
}

/// A Win32 auto-reset event.
struct Event(HANDLE);
unsafe impl Send for Event {}
unsafe impl Sync for Event {}
impl Event {
    fn new() -> Option<Event> {
        unsafe { CreateEventW(None, false, false, None) }.ok().map(Event)
    }
    fn set(&self) {
        let _ = unsafe { SetEvent(self.0) };
    }
    fn wait(&self, ms: u32) {
        unsafe {
            WaitForSingleObject(self.0, ms);
        }
    }
}
impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// What the caller's threads and the mixing thread share.
struct Shared {
    rate: i32,
    voices: Mutex<Vec<Voice>>,
    amb: Mutex<Option<Arc<[f32]>>>,
    amb_target: AtomicF32,
    quick: AtomicBool,
    running: AtomicBool,
    master: AtomicF32,
    /// set when a buffer comes back from the sound card (waveOut CALLBACK_EVENT)
    evt: Event,
    /// set when something wants to play while the mixer is paused
    wake: Event,
}

/// The open waveOut device and its buffers (only touched by the mixing thread until it has stopped).
struct Device {
    hwo: HWAVEOUT,
    hdrs: Vec<*mut WAVEHDR>,
    datas: Vec<*mut [i16]>,
}
unsafe impl Send for Device {}

pub struct Mixer {
    shared: Arc<Shared>,
    /// the device, handed back by the mixing thread when it stops
    thread: Mutex<Option<(std::thread::JoinHandle<Device>, mpsc::Receiver<()>)>>,
    ok: bool,
}

impl Mixer {
    pub fn new(rate: i32) -> Mixer {
        let (evt, wake) = (Event::new(), Event::new());
        let ok = evt.is_some() && wake.is_some();
        let (evt, wake) = (evt.unwrap_or(Event(HANDLE::default())), wake.unwrap_or(Event(HANDLE::default())));
        Mixer {
            shared: Arc::new(Shared {
                rate,
                voices: Mutex::new(Vec::new()),
                amb: Mutex::new(None),
                amb_target: AtomicF32::new(0.0),
                quick: AtomicBool::new(false),
                running: AtomicBool::new(false),
                master: AtomicF32::new(0.4),
                evt,
                wake,
            }),
            thread: Mutex::new(None),
            ok,
        }
    }

    /// Music level to fade to (0 = fade out).
    pub fn set_ambient_target(&self, value: f32) {
        self.shared.amb_target.set(value);
        if value > 0.0 {
            self.shared.wake.set();
        }
    }

    /// Overall loudness of everything (sounds and music).
    pub fn master(&self) -> f32 {
        self.shared.master.get()
    }
    pub fn set_master(&self, v: f32) {
        self.shared.master.set(v);
    }

    pub fn set_ambient(&self, data: Arc<[f32]>) {
        if let Ok(mut a) = self.shared.amb.lock() {
            *a = Some(data);
        }
    }

    pub fn fade_out_quick(&self) {
        self.shared.quick.store(true, Ordering::Relaxed);
        self.shared.amb_target.set(0.0);
        if let Ok(mut v) = self.shared.voices.lock() {
            v.clear();
        }
    }

    /// Opens the default audio device and starts the mixing thread. False if there is no device.
    pub fn open(&self) -> bool {
        if !self.ok {
            return false;
        }
        let Ok(mut slot) = self.thread.lock() else { return false };
        if slot.is_some() {
            return true;
        }
        let rate = self.shared.rate as u32;
        let fmt = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: 2,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * 4,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut hwo = HWAVEOUT::default();
        let r = unsafe {
            waveOutOpen(Some(&mut hwo), WAVE_MAPPER, &fmt, Some(self.shared.evt.0 .0 as usize), Some(0), CALLBACK_EVENT)
        };
        if r != 0 {
            return false;
        }
        let mut dev = Device { hwo, hdrs: Vec::with_capacity(NUM_BUF), datas: Vec::with_capacity(NUM_BUF) };
        for _ in 0..NUM_BUF {
            let data: *mut [i16] = Box::into_raw(vec![0i16; FRAMES * 2].into_boxed_slice());
            let hdr = Box::into_raw(Box::new(WAVEHDR {
                lpData: windows::core::PSTR(data as *mut u8),
                dwBufferLength: (FRAMES * 4) as u32,
                ..Default::default()
            }));
            unsafe {
                waveOutPrepareHeader(hwo, hdr, HDR_SIZE);
            }
            dev.hdrs.push(hdr);
            dev.datas.push(data);
        }
        self.shared.running.store(true, Ordering::SeqCst);
        let sh = self.shared.clone();
        let (done_tx, done_rx) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("gs_sound mixer".into()).spawn(move || {
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
            }
            let dev = run(&sh, dev);
            let _ = done_tx.send(());
            dev
        });
        match spawned {
            Ok(h) => {
                *slot = Some((h, done_rx));
                true
            }
            Err(e) => {
                gs_core::log::err("Mixer.Open", &e);
                self.shared.running.store(false, Ordering::SeqCst);
                false
            }
        }
    }

    pub fn play(&self, data: Arc<[f32]>, pan: f32, gain: f32) {
        let v = Voice {
            l: (if pan > 0.0 { 1.0 - pan * 0.55 } else { 1.0 }) * gain,
            r: (if pan < 0.0 { 1.0 + pan * 0.55 } else { 1.0 }) * gain,
            data,
            pos: 0,
        };
        if let Ok(mut voices) = self.shared.voices.lock() {
            if voices.len() >= MAX_VOICES {
                voices.remove(0);
            }
            voices.push(v);
        }
        self.shared.wake.set();
    }

    /// Stops the mixing thread and closes the device.
    pub fn close(&self) {
        self.shared.running.store(false, Ordering::SeqCst);
        self.shared.evt.set();
        self.shared.wake.set();
        let taken = self.thread.lock().ok().and_then(|mut t| t.take());
        let Some((handle, done)) = taken else { return };
        // C# waited up to 300 ms for the thread. If it hasn't stopped by then, the buffers are left alone
        // (it may still be writing into them) instead of being freed under it.
        if done.recv_timeout(Duration::from_millis(300)).is_err() {
            return;
        }
        let Ok(dev) = handle.join() else { return };
        unsafe {
            waveOutReset(dev.hwo);
            for i in 0..dev.hdrs.len() {
                waveOutUnprepareHeader(dev.hwo, dev.hdrs[i], HDR_SIZE);
                drop(Box::from_raw(dev.hdrs[i]));
                drop(Box::from_raw(dev.datas[i]));
            }
            waveOutClose(dev.hwo);
        }
    }
}

impl Drop for Mixer {
    fn drop(&mut self) {
        self.close();
    }
}

/// The mixing thread state (Loop / Submit / Fill in version 2).
struct Mix {
    mix: Vec<f32>,
    amb_pos: usize,
    amb_gain: f32,
    idle_buffers: i32,
}

fn run(sh: &Shared, dev: Device) -> Device {
    let mut m = Mix { mix: vec![0f32; FRAMES * 2], amb_pos: 0, amb_gain: 0.0, idle_buffers: 0 };
    let mut paused = false;
    for i in 0..NUM_BUF {
        submit(sh, &dev, &mut m, i);
    }
    while sh.running.load(Ordering::SeqCst) {
        sh.evt.wait(30);
        if !sh.running.load(Ordering::SeqCst) {
            break;
        }
        // after a second of silence, stop feeding the sound card at all until something plays
        if !paused && m.idle_buffers > 75 {
            paused = true;
            unsafe {
                waveOutReset(dev.hwo);
            }
        }
        if paused {
            sh.wake.wait(INFINITE);
            if !sh.running.load(Ordering::SeqCst) {
                break;
            }
            paused = false;
            m.idle_buffers = 0;
        }
        for i in 0..NUM_BUF {
            let flags = unsafe { std::ptr::read_volatile(std::ptr::addr_of!((*dev.hdrs[i]).dwFlags)) };
            if flags & 1 != 0 {
                submit(sh, &dev, &mut m, i);
            }
        }
    }
    dev
}

fn submit(sh: &Shared, dev: &Device, m: &mut Mix, i: usize) {
    // the buffer is back from the sound card (or never sent), so it's ours to write
    let data: *mut [i16] = dev.datas[i];
    let pcm: &mut [i16] = unsafe { &mut *data };
    fill(sh, m, pcm);
    unsafe {
        waveOutWrite(dev.hwo, dev.hdrs[i], HDR_SIZE);
    }
}

fn fill(sh: &Shared, m: &mut Mix, pcm: &mut [i16]) {
    let mix = &mut m.mix;
    mix.iter_mut().for_each(|x| *x = 0.0);
    let mut silent = true;
    if let Ok(mut voices) = sh.voices.lock() {
        for v in (0..voices.len()).rev() {
            let vo = &mut voices[v];
            let d = &vo.data;
            let p = vo.pos;
            let n = FRAMES.min((d.len() - p) / 2);
            let (l, r) = (vo.l, vo.r);
            for f in 0..n {
                mix[2 * f] += d[p + 2 * f] * l;
                mix[2 * f + 1] += d[p + 2 * f + 1] * r;
            }
            vo.pos = p + n * 2;
            let finished = vo.pos + 1 >= d.len();
            if finished {
                voices.remove(v);
            }
        }
    }
    let amb = sh.amb.lock().ok().and_then(|a| a.clone());
    if let Some(a) = amb.filter(|a| a.len() >= 2) {
        let target = sh.amb_target.get();
        let mut g = m.amb_gain;
        let step = 1f32 / (sh.rate as f32 * if sh.quick.load(Ordering::Relaxed) { 0.1f32 } else { 1.6f32 });
        for f in 0..FRAMES {
            if g < target {
                g += step * 0.6;
                if g > target {
                    g = target;
                }
            } else if g > target {
                g -= step;
                if g < target {
                    g = target;
                }
            }
            if m.amb_pos + 1 >= a.len() {
                m.amb_pos = 0;
            }
            if g > 0.0 {
                mix[2 * f] += a[m.amb_pos] * g;
                mix[2 * f + 1] += a[m.amb_pos + 1] * g;
            }
            m.amb_pos += 2;
            if m.amb_pos >= a.len() {
                m.amb_pos = 0;
            }
        }
        m.amb_gain = g;
    }
    if let Ok(voices) = sh.voices.lock() {
        silent = voices.is_empty();
    }
    if silent && m.amb_gain <= 0.0 && sh.amb_target.get() <= 0.0 {
        m.idle_buffers += 1;
    } else {
        m.idle_buffers = 0;
    }
    let master = sh.master.get();
    for (i, out) in pcm.iter_mut().enumerate().take(mix.len()) {
        let mut s = mix[i] * master;
        // gentle limiter so stacked sounds never crackle
        if s > 0.8 {
            s = 0.8 + (s - 0.8) / (1.0 + (s - 0.8) * 5.0);
        } else if s < -0.8 {
            s = -0.8 + (s + 0.8) / (1.0 - (s + 0.8) * 5.0);
        }
        s = s.clamp(-1.0, 1.0);
        *out = (s * 32000.0) as i16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixes_voices_with_pan_and_limits() {
        let sh = Mixer::new(44100);
        sh.set_master(1.0);
        let data: Arc<[f32]> = vec![0.5f32; 100].into();
        sh.play(data.clone(), 1.0, 1.0); // hard right: left at 0.45
        sh.play(data, 0.0, 2.0);
        let mut m = Mix { mix: vec![0f32; FRAMES * 2], amb_pos: 0, amb_gain: 0.0, idle_buffers: 0 };
        let mut pcm = vec![0i16; FRAMES * 2];
        fill(&sh.shared, &mut m, &mut pcm);
        // left: 0.5*0.45 + 0.5*2 = 1.225 -> limited; right: 0.5 + 1.0 = 1.5 -> limited
        let lim = |s: f32| 0.8 + (s - 0.8) / (1.0 + (s - 0.8) * 5.0);
        assert_eq!(pcm[0], (lim(0.5f32 * 0.45 + 0.5 * 2.0) * 32000.0) as i16);
        assert_eq!(pcm[1], (lim(0.5f32 + 1.0) * 32000.0) as i16);
        assert_eq!(pcm[100], 0);
        assert!(sh.shared.voices.lock().unwrap().is_empty(), "finished voices are dropped");
        assert_eq!(m.idle_buffers, 1);
    }

    #[test]
    fn ambient_fades_in() {
        let sh = Mixer::new(44100);
        sh.set_master(1.0);
        sh.set_ambient(vec![1.0f32; 1000].into());
        sh.set_ambient_target(0.2);
        let mut m = Mix { mix: vec![0f32; FRAMES * 2], amb_pos: 0, amb_gain: 0.0, idle_buffers: 0 };
        let mut pcm = vec![0i16; FRAMES * 2];
        fill(&sh.shared, &mut m, &mut pcm);
        let step = 1f32 / (44100f32 * 1.6f32) * 0.6;
        assert!((m.amb_gain - step * 600.0).abs() < 1e-6);
        assert_eq!(m.amb_pos, 200, "wraps around the loop");
        assert_eq!(m.idle_buffers, 0);
    }
}
