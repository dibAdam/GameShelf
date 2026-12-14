//! A small looping video player for the trailer previews (version 2 used WPF's MediaElement).
//!
//! * Video: Media Foundation's source reader decodes on a background thread (DXVA hardware decoding through a
//!   D3D11 device when it works, software otherwise), converts to RGB32 (on the GPU in the hardware case) and
//!   keeps a few frames ready ahead of the clock.
//! * Audio (a separate AAC file, as Steam serves them): decoded to float by Media Foundation and played through
//!   WASAPI shared mode on its own thread. While audio plays, its device clock is the master clock and the video
//!   follows it; without audio a wall clock is used.
//! * Both loop from the start when they end. The loop length is the video's length; the audio is cut or padded
//!   with silence to it, so the two stay in sync however many times the preview loops.
//!
//! Nothing here blocks the caller: `open` only starts the threads, errors arrive through `failed()`.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::core::{Interface, GUID, HSTRING};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8X8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioClient, IAudioClock, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows::Win32::System::Variant::VT_I8;

/// One decoded picture: straight RGBA8, opaque (alpha 255), row-major, `width * height * 4` bytes.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Counters for tests and diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// pictures that came out of the decoder
    pub decoded: u64,
    /// pictures handed out by `take_frame`
    pub shown: u64,
    /// pictures that were ready but replaced by a newer one before `take_frame` was called, or decoded too late
    pub dropped: u64,
    /// how many times the video went back to the start
    pub loops: u64,
    /// the video is decoded by the graphics card
    pub hardware: bool,
    /// the audio is playing and drives the clock
    pub audio: bool,
    /// the presentation clock in 100 ns units (continuous across loops)
    pub clock: i64,
    /// the loop length in 100 ns units (0 until known)
    pub loop_len: i64,
}

/// Settings for tests and the example; `Player::open` uses the defaults.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// try DXVA hardware decoding first (falls back to software when it can't be used)
    pub hardware: bool,
    /// decode as fast as possible instead of following the clock (benchmarks only; no audio)
    pub unpaced: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { hardware: true, unpaced: false }
    }
}

/// MFVideoFormat_ABGR32 (D3DFMT_A8B8G8R8: bytes R, G, B, A), missing from the windows crate
const MF_VIDEO_FORMAT_ABGR32: GUID = GUID::from_u128(0x00000020_0000_0010_8000_00aa00389b71);

/// 100 ns units per second (Media Foundation's time unit)
const SEC: i64 = 10_000_000;
/// pictures decoded ahead of the clock
const AHEAD: usize = 3;
/// a picture this late is not converted (the decoder is catching up)
const LATE: i64 = SEC * 15 / 100;
/// this far behind, the decoder jumps instead of catching up
const JUMP: i64 = 2 * SEC;
/// the audio position is extrapolated at most this far between device updates
const MAX_EXTRAPOLATE: i64 = SEC / 20;
/// audio buffer length
const AUDIO_BUFFER: i64 = SEC / 10;

struct Queued {
    t: i64,
    frame: Frame,
}

#[derive(Default)]
struct Queue {
    frames: VecDeque<Queued>,
    pool: Vec<Vec<u8>>,
    shown_any: bool,
}

/// The presentation clock in 100 ns units, continuous across loops.
struct Clock {
    /// audio drives the clock
    audio: bool,
    /// wall clock: the instant that was time 0
    wall_start: Option<Instant>,
    /// audio clock: the last device position and when it was read
    audio_pos: i64,
    audio_at: Option<Instant>,
    /// never goes backwards
    last: i64,
}

impl Clock {
    fn now(&mut self) -> i64 {
        let t = if self.audio {
            match self.audio_at {
                Some(at) => self.audio_pos + to_100ns(at.elapsed()).min(MAX_EXTRAPOLATE),
                None => 0,
            }
        } else {
            match self.wall_start {
                Some(s) => to_100ns(s.elapsed()),
                None => 0,
            }
        };
        if t > self.last {
            self.last = t;
        }
        self.last
    }

    /// The audio stopped (or never started): carry on from where it was with the wall clock.
    fn audio_lost(&mut self, started: bool) {
        if !self.audio {
            return;
        }
        let cur = self.now();
        self.audio = false;
        self.wall_start = if started { Some(instant_minus(cur)) } else { None };
    }
}

fn to_100ns(d: Duration) -> i64 {
    i64::try_from(d.as_nanos() / 100).unwrap_or(i64::MAX)
}

fn instant_minus(t: i64) -> Instant {
    let now = Instant::now();
    now.checked_sub(Duration::from_nanos(t.max(0) as u64 * 100)).unwrap_or(now)
}

struct Shared {
    stop: AtomicBool,
    q: Mutex<Queue>,
    cv: Condvar,
    clock: Mutex<Clock>,
    volume: AtomicU32,
    first: AtomicBool,
    failed: Mutex<Option<String>>,
    /// video length in 100 ns (0 = not known yet); set before the first frame when the file says it
    loop_len: AtomicI64,
    /// the audio thread's wake-up event (as an integer so it can be shared), 0 when there is none
    audio_event: Mutex<isize>,
    hardware: AtomicBool,
    unpaced: bool,
    decoded: AtomicU64,
    shown: AtomicU64,
    dropped: AtomicU64,
    loops: AtomicU64,
    /// called when a picture is queued while none was waiting (the window loop sleeps until then)
    waker: Mutex<Option<Waker>>,
}

/// Something to call when a new picture is ready.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
    fn now(&self) -> i64 {
        lock(&self.clock).now()
    }
    fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }
    fn fail(&self, e: String) {
        gs_core::log::err("Player", &e);
        {
            let mut f = lock(&self.failed);
            if f.is_none() {
                *f = Some(e);
            }
        }
        self.stop.store(true, Ordering::Release);
        self.cv.notify_all();
        self.wake_audio();
    }
    fn wake_audio(&self) {
        let h = lock(&self.audio_event);
        if *h != 0 {
            // SAFETY: the handle stays open while it is registered (the audio thread closes it under this lock).
            unsafe {
                let _ = SetEvent(HANDLE(*h as *mut core::ffi::c_void));
            }
        }
    }
}

/// A looping trailer preview: a video file and an optional separate audio file.
pub struct Player {
    sh: Arc<Shared>,
}

impl Player {
    /// Starts playing at once (in the background). `volume` is 0..1. An audio file that doesn't exist is ignored.
    pub fn open(video: &str, audio: Option<&str>, volume: f32) -> Result<Player, String> {
        Self::open_with(video, audio, volume, Options::default())
    }

    pub fn open_with(video: &str, audio: Option<&str>, volume: f32, opt: Options) -> Result<Player, String> {
        if !Path::new(video).is_file() {
            return Err(format!("{video}: file not found"));
        }
        let audio = if opt.unpaced { None } else { audio.filter(|a| Path::new(a).is_file()) };
        let sh = Arc::new(Shared {
            stop: AtomicBool::new(false),
            q: Mutex::new(Queue::default()),
            cv: Condvar::new(),
            clock: Mutex::new(Clock { audio: audio.is_some(), wall_start: None, audio_pos: 0, audio_at: None, last: 0 }),
            volume: AtomicU32::new(clamp_volume(volume).to_bits()),
            first: AtomicBool::new(false),
            failed: Mutex::new(None),
            loop_len: AtomicI64::new(0),
            audio_event: Mutex::new(0),
            hardware: AtomicBool::new(false),
            unpaced: opt.unpaced,
            decoded: AtomicU64::new(0),
            shown: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            loops: AtomicU64::new(0),
            waker: Mutex::new(None),
        });
        let (s, v) = (sh.clone(), video.to_string());
        let hw = opt.hardware;
        let live = Live::new();
        std::thread::Builder::new()
            .name("gs-trailer-video".into())
            .spawn(move || {
                let _live = live;
                video_main(s, v, hw)
            })
            .map_err(|e| format!("Player: {e}"))?;
        if let Some(a) = audio {
            let (s, a) = (sh.clone(), a.to_string());
            let live = Live::new();
            let spawned = std::thread::Builder::new().name("gs-trailer-audio".into()).spawn(move || {
                let _live = live;
                audio_main(s, a)
            });
            if let Err(e) = spawned {
                gs_core::log::err("Player", &e);
                lock(&sh.clock).audio_lost(false);
            }
        }
        Ok(Player { sh })
    }

    /// The newest picture that is due now, or None when nothing new is due since the last call.
    /// The very first picture is handed out as soon as it is decoded.
    pub fn take_frame(&mut self) -> Option<Frame> {
        let sh = &*self.sh;
        let now = if sh.unpaced { i64::MAX } else { sh.now() };
        let mut q = lock(&sh.q);
        let mut best: Option<Frame> = None;
        if !q.shown_any {
            if let Some(f) = q.frames.pop_front() {
                best = Some(f.frame);
            }
        }
        while q.frames.front().is_some_and(|f| f.t <= now) {
            let Some(f) = q.frames.pop_front() else { break };
            if let Some(old) = best.replace(f.frame) {
                sh.dropped.fetch_add(1, Ordering::Relaxed);
                recycle_into(&mut q, old.rgba);
            }
        }
        if best.is_some() {
            q.shown_any = true;
            sh.shown.fetch_add(1, Ordering::Relaxed);
            drop(q);
            sh.cv.notify_all();
        }
        best
    }

    /// How long until the next decoded picture is due, so a caller can sleep until then instead of polling.
    /// None when no picture is waiting yet (the decoder is still on it): poll again shortly.
    pub fn next_due_in(&self) -> Option<std::time::Duration> {
        let sh = &*self.sh;
        let t = {
            let q = lock(&sh.q);
            if !q.shown_any && !q.frames.is_empty() {
                return Some(std::time::Duration::ZERO);
            }
            q.frames.front()?.t
        };
        let now = if sh.unpaced { i64::MAX } else { sh.now() };
        // the clock counts in 100 ns units
        Some(std::time::Duration::from_nanos(t.saturating_sub(now).max(0) as u64 * 100))
    }

    /// Calls `w` (from the decoding thread) whenever a picture is queued while none was waiting, so a caller
    /// can sleep until `next_due_in` instead of polling.
    pub fn set_waker(&mut self, w: Waker) {
        *lock(&self.sh.waker) = Some(w);
    }

    /// Gives a picture's memory back so the next one doesn't need a new allocation (optional).
    pub fn recycle(&self, frame: Frame) {
        recycle_into(&mut lock(&self.sh.q), frame.rgba);
    }

    /// 0..1 (linear gain on the samples), heard within ~0.1 s (the audio buffer).
    pub fn set_volume(&self, v: f32) {
        self.sh.volume.store(clamp_volume(v).to_bits(), Ordering::Relaxed);
    }

    /// The first picture has been decoded (the video "opened"): start the fade-in.
    pub fn first_frame_ready(&self) -> bool {
        self.sh.first.load(Ordering::Acquire)
    }

    /// Why the video can't play (already written to error.log). The audio failing is not an error: the video
    /// carries on silently.
    pub fn failed(&self) -> Option<String> {
        lock(&self.sh.failed).clone()
    }

    pub fn stats(&self) -> Stats {
        let sh = &*self.sh;
        let (audio, clock) = {
            let mut c = lock(&sh.clock);
            (c.audio, if sh.unpaced { 0 } else { c.now() })
        };
        Stats {
            decoded: sh.decoded.load(Ordering::Relaxed),
            shown: sh.shown.load(Ordering::Relaxed),
            dropped: sh.dropped.load(Ordering::Relaxed),
            loops: sh.loops.load(Ordering::Relaxed),
            hardware: sh.hardware.load(Ordering::Relaxed),
            audio,
            loop_len: sh.loop_len.load(Ordering::Relaxed),
            clock,
        }
    }
}

impl Drop for Player {
    /// Returns at once: the threads notice within a few milliseconds (one decode step or audio period) and
    /// release the decoder, the graphics device and the audio device on their own.
    fn drop(&mut self) {
        self.sh.stop.store(true, Ordering::Release);
        self.sh.cv.notify_all();
        self.sh.wake_audio();
    }
}

static LIVE: AtomicUsize = AtomicUsize::new(0);

/// Counts a running player thread.
struct Live;

impl Live {
    fn new() -> Live {
        LIVE.fetch_add(1, Ordering::AcqRel);
        Live
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Player threads still running, including ones of dropped players that are still shutting down.
pub fn live_threads() -> usize {
    LIVE.load(Ordering::Acquire)
}

fn clamp_volume(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(0.0, 1.0)
    }
}

fn recycle_into(q: &mut Queue, buf: Vec<u8>) {
    if q.pool.len() < AHEAD + 2 {
        q.pool.push(buf);
    }
}

// ---------------------------------------------------------------------------------------------- per thread

/// COM (multithreaded) and Media Foundation for the current thread, released when dropped.
struct MfThread {
    com: bool,
}

impl MfThread {
    fn init() -> Result<MfThread, String> {
        // SAFETY: plain initialisation calls, undone in Drop on the same thread.
        unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_LITE) {
                if com {
                    CoUninitialize();
                }
                return Err(format!("MFStartup: {e}"));
            }
            Ok(MfThread { com })
        }
    }
}

impl Drop for MfThread {
    fn drop(&mut self) {
        // SAFETY: matches the successful calls in init; every COM object of the thread is released by now.
        unsafe {
            let _ = MFShutdown();
            if self.com {
                CoUninitialize();
            }
        }
    }
}

fn hr(place: &str) -> impl Fn(windows::core::Error) -> String + '_ {
    move |e| format!("{place}: {e}")
}

fn stream(c: MF_SOURCE_READER_CONSTANTS) -> u32 {
    c.0 as u32
}

unsafe fn seek(reader: &IMFSourceReader, pos: i64) -> Result<(), String> {
    let mut pv = PROPVARIANT::default();
    (*pv.Anonymous.Anonymous).vt = VT_I8;
    (*pv.Anonymous.Anonymous).Anonymous.hVal = pos.max(0);
    reader.SetCurrentPosition(&GUID::zeroed(), &pv).map_err(hr("seek"))
}

// ---------------------------------------------------------------------------------------------- video

/// The decoder's output picture layout.
struct Format {
    /// buffer size in pixels
    width: u32,
    height: u32,
    /// bytes per row when the buffer isn't 2D-aware (negative: bottom-up)
    stride: i32,
    /// visible area
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    /// the pixels are R, G, B, A in memory already (else B, G, R, X)
    rgba: bool,
}

impl Format {
    unsafe fn read(reader: &IMFSourceReader, rgba: bool) -> Result<Format, String> {
        let t = reader.GetCurrentMediaType(stream(MF_SOURCE_READER_FIRST_VIDEO_STREAM)).map_err(hr("output type"))?;
        let size = t.GetUINT64(&MF_MT_FRAME_SIZE).map_err(hr("frame size"))?;
        let (width, height) = ((size >> 32) as u32, size as u32);
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            return Err(format!("bad frame size {width}x{height}"));
        }
        let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or(width as i32 * 4);
        let (mut x, mut y, mut w, mut h) = (0, 0, width, height);
        let mut blob = [0u8; std::mem::size_of::<MFVideoArea>()];
        if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut blob, None).is_ok() {
            let a: MFVideoArea = std::ptr::read_unaligned(blob.as_ptr() as *const MFVideoArea);
            let (ax, ay, aw, ah) = (a.OffsetX.value as i64, a.OffsetY.value as i64, a.Area.cx as i64, a.Area.cy as i64);
            if ax >= 0 && ay >= 0 && aw > 0 && ah > 0 && ax + aw <= width as i64 && ay + ah <= height as i64 {
                (x, y, w, h) = (ax as u32, ay as u32, aw as u32, ah as u32);
            }
        }
        Ok(Format { width, height, stride, x, y, w, h, rgba })
    }
}

fn video_main(sh: Arc<Shared>, path: String, hardware: bool) {
    let mf = match MfThread::init() {
        Ok(m) => m,
        Err(e) => return sh.fail(e),
    };
    let mut result = Ok(());
    for hw in [true, false] {
        if hw && !hardware {
            continue;
        }
        let before = sh.decoded.load(Ordering::Relaxed);
        // SAFETY: Media Foundation calls on this thread, which has COM and MF started.
        result = unsafe { play_video(&sh, &path, hw) };
        // the graphics card can't decode this one: software
        if hw && result.is_err() && sh.decoded.load(Ordering::Relaxed) == before && !sh.stopped() {
            continue;
        }
        break;
    }
    if let Err(e) = result {
        if !sh.stopped() {
            sh.fail(e);
        }
    }
    drop(mf);
}

/// The decoder's graphics device; outlives the source reader.
struct D3d {
    dev: ID3D11Device,
    _mgr: IMFDXGIDeviceManager,
}

impl Drop for D3d {
    fn drop(&mut self) {
        // D3D11 frees released objects lazily; this makes the driver give their memory back now
        // SAFETY: the reader and every texture of this device are released by now (declared after it).
        unsafe {
            if let Ok(ctx) = self.dev.GetImmediateContext() {
                ctx.ClearState();
                ctx.Flush();
            }
        }
    }
}

/// A D3D11 device on the default graphics adapter, shared with Media Foundation for DXVA decoding.
unsafe fn d3d_manager() -> Result<(ID3D11Device, IMFDXGIDeviceManager), String> {
    let mut dev: Option<ID3D11Device> = None;
    D3D11CreateDevice(
        None,
        D3D_DRIVER_TYPE_HARDWARE,
        HMODULE::default(),
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        None,
        D3D11_SDK_VERSION,
        Some(&mut dev),
        None,
        None,
    )
    .map_err(hr("D3D11CreateDevice"))?;
    let dev = dev.ok_or("D3D11CreateDevice: no device")?;
    if let Ok(mt) = dev.cast::<ID3D11Multithread>() {
        let _ = mt.SetMultithreadProtected(true);
    }
    let mut token = 0u32;
    let mut mgr: Option<IMFDXGIDeviceManager> = None;
    MFCreateDXGIDeviceManager(&mut token, &mut mgr).map_err(hr("MFCreateDXGIDeviceManager"))?;
    let mgr = mgr.ok_or("MFCreateDXGIDeviceManager: no manager")?;
    mgr.ResetDevice(&dev, token).map_err(hr("ResetDevice"))?;
    Ok((dev, mgr))
}

unsafe fn play_video(sh: &Shared, path: &str, hw: bool) -> Result<(), String> {
    let mut attrs: Option<IMFAttributes> = None;
    MFCreateAttributes(&mut attrs, 4).map_err(hr("MFCreateAttributes"))?;
    let attrs = attrs.ok_or("MFCreateAttributes: none")?;
    // keeps the device alive as long as the reader
    let _d3d = if hw {
        let (dev, mgr) = d3d_manager()?;
        attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &mgr).map_err(hr("attributes"))?;
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1).map_err(hr("attributes"))?;
        attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1).map_err(hr("attributes"))?;
        Some(D3d { dev, _mgr: mgr })
    } else {
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1).map_err(hr("attributes"))?;
        None
    };
    let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), &attrs).map_err(hr("open video"))?;
    let mut readback = _d3d.as_ref().and_then(|d| Readback::new(&d.dev));
    let video = stream(MF_SOURCE_READER_FIRST_VIDEO_STREAM);
    let _ = reader.SetStreamSelection(stream(MF_SOURCE_READER_ALL_STREAMS), false);
    reader.SetStreamSelection(video, true).map_err(hr("no video"))?;
    // RGBA straight from the GPU's video processor when it can (no swizzle), else BGRX
    let mut rgba = false;
    for subtype in [MF_VIDEO_FORMAT_ABGR32, MFVideoFormat_RGB32] {
        if subtype == MF_VIDEO_FORMAT_ABGR32 && !hw {
            continue;
        }
        let mt = MFCreateMediaType().map_err(hr("MFCreateMediaType"))?;
        mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(hr("media type"))?;
        mt.SetGUID(&MF_MT_SUBTYPE, &subtype).map_err(hr("media type"))?;
        match reader.SetCurrentMediaType(video, None, &mt) {
            Ok(()) => {
                rgba = subtype == MF_VIDEO_FORMAT_ABGR32;
                break;
            }
            Err(e) if subtype == MFVideoFormat_RGB32 => return Err(format!("RGB32 output: {e}")),
            Err(_) => {}
        }
    }
    let mut fmt = Format::read(&reader, rgba)?;
    // Media Foundation gives no duration for these files (and a header duration would be the whole trailer's)
    let len = crate::mp4::fragmented_length(path).unwrap_or(0);
    if len > 0 {
        sh.loop_len.store(len, Ordering::Release);
    }
    sh.hardware.store(hw, Ordering::Relaxed);

    let mut offset = 0i64; // where the current pass starts on the continuous timeline
    let mut pass_end = 0i64; // end of the last picture of this pass (content time)
    let mut empty_passes = 0;
    let mut since_start = 0u64;
    loop {
        {
            let mut q = lock(&sh.q);
            while q.frames.len() >= AHEAD && !sh.stopped() {
                q = sh.cv.wait_timeout(q, Duration::from_millis(50)).map(|r| r.0).unwrap_or_else(|p| p.into_inner().0);
            }
        }
        if sh.stopped() {
            return Ok(());
        }
        let (mut flags, mut ts, mut sample) = (0u32, 0i64, None::<IMFSample>);
        reader.ReadSample(video, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample)).map_err(hr("decode"))?;
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            return Err("decode: the stream failed".into());
        }
        if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
            fmt = Format::read(&reader, fmt.rgba)?;
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            if since_start == 0 {
                empty_passes += 1;
                if empty_passes >= 2 {
                    return Err("the video has no pictures".into());
                }
            }
            let known = sh.loop_len.load(Ordering::Acquire);
            let l = if known > 0 { known } else { pass_end };
            if known <= 0 && pass_end > 0 {
                sh.loop_len.store(pass_end, Ordering::Release);
            }
            offset += l.max(1);
            pass_end = 0;
            since_start = 0;
            sh.loops.fetch_add(1, Ordering::Relaxed);
            seek(&reader, 0)?;
            continue;
        }
        let Some(sample) = sample else { continue };
        let known = sh.loop_len.load(Ordering::Acquire);
        if known > 0 && ts >= known + SEC / 10 {
            continue; // past the loop length
        }
        since_start += 1;
        empty_passes = 0;
        sh.decoded.fetch_add(1, Ordering::Relaxed);
        let d = sample.GetSampleDuration().unwrap_or(0).max(0);
        pass_end = pass_end.max(ts + d);
        let t = offset + ts;
        if sh.first.load(Ordering::Acquire) && !sh.unpaced {
            let now = sh.now();
            if t < now - LATE {
                sh.dropped.fetch_add(1, Ordering::Relaxed);
                if now - t > JUMP && known > 0 {
                    // far behind (nobody took pictures for a while): jump to where the clock is
                    let k = (now - offset) / known;
                    offset += k * known;
                    if k > 0 {
                        sh.loops.fetch_add(k as u64, Ordering::Relaxed);
                    }
                    seek(&reader, now - offset)?;
                    pass_end = 0;
                }
                continue;
            }
        }
        let buf = {
            let mut q = lock(&sh.q);
            let need = fmt.w as usize * fmt.h as usize * 4;
            match q.pool.iter().position(|b| b.len() == need) {
                Some(i) => q.pool.swap_remove(i),
                None => vec![0u8; need],
            }
        };
        let frame = copy_frame(&sample, &fmt, readback.as_mut(), buf)?;
        drop(sample);
        let first = !sh.first.load(Ordering::Acquire);
        let was_empty = {
            let mut q = lock(&sh.q);
            let e = q.frames.is_empty();
            q.frames.push_back(Queued { t, frame });
            e
        };
        if was_empty {
            let w = lock(&sh.waker).clone();
            if let Some(w) = w {
                w();
            }
        }
        if first {
            let mut c = lock(&sh.clock);
            if !c.audio {
                c.wall_start = Some(instant_minus(t));
            }
            sh.first.store(true, Ordering::Release);
        }
    }
}

/// Copies decoded GPU pictures to memory through one staging texture that is kept (instead of Media
/// Foundation's own copy into a temporary buffer, which costs another pass over the picture).
struct Readback {
    ctx: ID3D11DeviceContext,
    dev: ID3D11Device,
    staging: Option<(ID3D11Texture2D, D3D11_TEXTURE2D_DESC)>,
}

impl Readback {
    unsafe fn new(dev: &ID3D11Device) -> Option<Readback> {
        Some(Readback { ctx: dev.GetImmediateContext().ok()?, dev: dev.clone(), staging: None })
    }

    /// Ok(false): not a GPU picture this can read (the caller uses the buffer's own lock).
    unsafe fn copy(&mut self, mb: &IMFMediaBuffer, fmt: &Format, out: &mut [u8]) -> Result<bool, String> {
        let Ok(db) = mb.cast::<IMFDXGIBuffer>() else { return Ok(false) };
        let mut raw = std::ptr::null_mut();
        if db.GetResource(&ID3D11Texture2D::IID, &mut raw).is_err() || raw.is_null() {
            return Ok(false);
        }
        let src = ID3D11Texture2D::from_raw(raw);
        let sub = db.GetSubresourceIndex().unwrap_or(0);
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        src.GetDesc(&mut desc);
        let rgba = match desc.Format {
            DXGI_FORMAT_R8G8B8A8_UNORM => true,
            DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8X8_UNORM => false,
            _ => return Ok(false),
        };
        if desc.Width < fmt.x + fmt.w || desc.Height < fmt.y + fmt.h {
            return Ok(false);
        }
        let same = |d: &D3D11_TEXTURE2D_DESC| d.Width == desc.Width && d.Height == desc.Height && d.Format == desc.Format;
        if !self.staging.as_ref().is_some_and(|(_, d)| same(d)) {
            let sd = D3D11_TEXTURE2D_DESC {
                Width: desc.Width,
                Height: desc.Height,
                MipLevels: 1,
                ArraySize: 1,
                Format: desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut t = None;
            self.dev.CreateTexture2D(&sd, None, Some(&mut t)).map_err(hr("staging texture"))?;
            self.staging = Some((t.ok_or("staging texture: none")?, sd));
        }
        let Some((staging, _)) = &self.staging else { return Ok(false) };
        self.ctx.CopySubresourceRegion(staging, 0, 0, 0, 0, &src, sub, None);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        self.ctx.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut m)).map_err(hr("Map"))?;
        if !m.pData.is_null() && m.RowPitch >= fmt.width.min(desc.Width) * 4 {
            convert(m.pData as *const u8, m.RowPitch as isize, fmt, rgba, out);
        }
        self.ctx.Unmap(staging, 0);
        Ok(true)
    }
}

/// The sample's picture as RGBA (cropped to the visible area).
unsafe fn copy_frame(sample: &IMFSample, fmt: &Format, rb: Option<&mut Readback>, mut out: Vec<u8>) -> Result<Frame, String> {
    let mb = if sample.GetBufferCount().unwrap_or(1) == 1 {
        sample.GetBufferByIndex(0)
    } else {
        sample.ConvertToContiguousBuffer()
    }
    .map_err(hr("picture buffer"))?;
    if let Some(rb) = rb {
        if rb.copy(&mb, fmt, &mut out)? {
            return Ok(Frame { width: fmt.w, height: fmt.h, rgba: out });
        }
    }
    let row = fmt.width as isize * 4;
    if let Ok(b2) = mb.cast::<IMF2DBuffer>() {
        let (mut p, mut pitch) = (std::ptr::null_mut(), 0i32);
        b2.Lock2D(&mut p, &mut pitch).map_err(hr("Lock2D"))?;
        if !p.is_null() && (pitch as isize).abs() >= row {
            convert(p, pitch as isize, fmt, fmt.rgba, &mut out);
        }
        let _ = b2.Unlock2D();
    } else {
        let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
        mb.Lock(&mut p, None, Some(&mut len)).map_err(hr("Lock"))?;
        let stride = fmt.stride as isize;
        let need = stride.abs() * fmt.height as isize;
        if !p.is_null() && stride.abs() >= row && len as isize >= need {
            let scan0 = if stride < 0 { p.offset(need - stride.abs()) } else { p };
            convert(scan0, stride, fmt, fmt.rgba, &mut out);
        }
        let _ = mb.Unlock();
    }
    Ok(Frame { width: fmt.w, height: fmt.h, rgba: out })
}

/// Rows of RGBA or BGRX pixels (row 0 at `scan0`, `pitch` bytes apart) -> the visible area as opaque RGBA.
unsafe fn convert(scan0: *const u8, pitch: isize, fmt: &Format, rgba: bool, out: &mut [u8]) {
    let w = fmt.w as usize;
    for r in 0..fmt.h as usize {
        let src = scan0.offset((fmt.y as isize + r as isize) * pitch + fmt.x as isize * 4);
        let src = std::slice::from_raw_parts(src, w * 4);
        let dst = &mut out[r * w * 4..(r + 1) * w * 4];
        if rgba {
            dst.copy_from_slice(src);
        } else {
            bgrx_to_rgba(src, dst);
        }
    }
}

fn bgrx_to_rgba(src: &[u8], dst: &mut [u8]) {
    let (dst, _) = dst.as_chunks_mut::<4>();
    let (src, _) = src.as_chunks::<4>();
    for (d, s) in dst.iter_mut().zip(src) {
        let px = u32::from_le_bytes(*s);
        let v = 0xFF00_0000 | (px & 0x0000_FF00) | ((px >> 16) & 0xFF) | ((px & 0xFF) << 16);
        *d = v.to_le_bytes();
    }
}

// ---------------------------------------------------------------------------------------------- audio

struct Event(HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateEventW and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Registers the audio thread's event so Drop can wake it; unregisters before the event is closed.
struct EventReg<'a>(&'a Shared);

impl Drop for EventReg<'_> {
    fn drop(&mut self) {
        *lock(&self.0.audio_event) = 0;
    }
}

fn audio_main(sh: Arc<Shared>, path: String) {
    let r = match MfThread::init() {
        // SAFETY: Media Foundation and WASAPI calls on this thread, which has COM and MF started.
        Ok(_mf) => unsafe { play_audio(&sh, &path) },
        Err(e) => Err(e),
    };
    if let Err(e) = r {
        // logged once: without a sound device every trailer would add the same line
        static LOGGED: AtomicBool = AtomicBool::new(false);
        if !sh.stopped() && !LOGGED.swap(true, Ordering::Relaxed) {
            gs_core::log::err("Player.Audio", &e);
        }
    }
    // (under the clock lock, like the video thread's first picture, so neither can miss the other)
    let mut c = lock(&sh.clock);
    let started = sh.first.load(Ordering::Acquire);
    c.audio_lost(started);
}

/// Decoded audio, looped to the video's length.
struct AudioSource {
    reader: IMFSourceReader,
    channels: usize,
    rate: i64,
    fifo: VecDeque<f32>,
    /// frames produced in this pass
    in_pass: i64,
    ended: bool,
    empty_passes: u32,
}

impl AudioSource {
    fn loop_frames(&self, sh: &Shared) -> i64 {
        let l = sh.loop_len.load(Ordering::Acquire);
        if l > 0 {
            ((l as i128 * self.rate as i128 + SEC as i128 / 2) / SEC as i128) as i64
        } else {
            0
        }
    }

    unsafe fn restart(&mut self) -> Result<(), String> {
        seek(&self.reader, 0)?;
        self.in_pass = 0;
        self.ended = false;
        Ok(())
    }

    fn silence(&mut self, frames: i64) {
        let n = frames.max(0) as usize * self.channels;
        self.fifo.extend(std::iter::repeat_n(0.0f32, n));
        self.in_pass += frames.max(0);
    }

    /// Adds the next piece of audio to the fifo.
    unsafe fn produce(&mut self, sh: &Shared) -> Result<(), String> {
        let lf = self.loop_frames(sh);
        if lf > 0 && self.in_pass >= lf {
            return self.restart();
        }
        if self.ended {
            if lf > 0 {
                // the audio is shorter than the video: silence until the video loops
                self.silence((lf - self.in_pass).min(self.rate / 10));
                return Ok(());
            }
            return self.restart();
        }
        let s = stream(MF_SOURCE_READER_FIRST_AUDIO_STREAM);
        let (mut flags, mut ts, mut sample) = (0u32, 0i64, None::<IMFSample>);
        self.reader.ReadSample(s, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample)).map_err(hr("decode audio"))?;
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            return Err("decode audio: the stream failed".into());
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            if self.in_pass == 0 {
                self.empty_passes += 1;
                if self.empty_passes >= 2 {
                    return Err("the audio has no samples".into());
                }
            }
            self.ended = true;
            return Ok(());
        }
        let Some(sample) = sample else { return Ok(()) };
        self.empty_passes = 0;
        // a gap (or a late start) is filled with silence
        let at = ((ts.max(0) as i128 * self.rate as i128) / SEC as i128) as i64;
        if at > self.in_pass + self.rate / 1000 {
            let mut gap = at - self.in_pass;
            if lf > 0 {
                gap = gap.min(lf - self.in_pass);
            }
            self.silence(gap.min(self.rate * 5));
        }
        let buf = sample.ConvertToContiguousBuffer().map_err(hr("audio buffer"))?;
        let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
        buf.Lock(&mut p, None, Some(&mut len)).map_err(hr("audio Lock"))?;
        if !p.is_null() {
            let n = len as usize / 4 / self.channels * self.channels;
            let data = std::slice::from_raw_parts(p as *const f32, n);
            let mut frames = (n / self.channels) as i64;
            if lf > 0 {
                frames = frames.min(lf - self.in_pass).max(0);
            }
            self.fifo.extend(&data[..frames as usize * self.channels]);
            self.in_pass += frames;
        }
        let _ = buf.Unlock();
        Ok(())
    }
}

unsafe fn play_audio(sh: &Shared, path: &str) -> Result<(), String> {
    let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), None).map_err(hr("open audio"))?;
    let s = stream(MF_SOURCE_READER_FIRST_AUDIO_STREAM);
    let _ = reader.SetStreamSelection(stream(MF_SOURCE_READER_ALL_STREAMS), false);
    reader.SetStreamSelection(s, true).map_err(hr("no audio"))?;
    let mt = MFCreateMediaType().map_err(hr("MFCreateMediaType"))?;
    mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).map_err(hr("media type"))?;
    mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float).map_err(hr("media type"))?;
    reader.SetCurrentMediaType(s, None, &mt).map_err(hr("float output"))?;
    let cur = reader.GetCurrentMediaType(s).map_err(hr("audio type"))?;
    let channels = cur.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).map_err(hr("channels"))?;
    let rate = cur.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).map_err(hr("sample rate"))?;
    if channels == 0 || channels > 8 || !(8000..=384_000).contains(&rate) {
        return Err(format!("unsupported audio: {channels} channels, {rate} Hz"));
    }

    let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(hr("audio devices"))?;
    let device = en.GetDefaultAudioEndpoint(eRender, eConsole).map_err(hr("default audio device"))?;
    let client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(hr("audio client"))?;
    let block = (channels * 4) as u16;
    let wfx = WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
            nChannels: channels as u16,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * block as u32,
            nBlockAlign: block,
            wBitsPerSample: 32,
            cbSize: (std::mem::size_of::<WAVEFORMATEXTENSIBLE>() - std::mem::size_of::<WAVEFORMATEX>()) as u16,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 { wValidBitsPerSample: 32 },
        dwChannelMask: match channels {
            1 => 0x4,   // front centre
            2 => 0x3,   // front left, right
            6 => 0x3F,  // 5.1
            8 => 0x63F, // 7.1
            _ => 0,
        },
        SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
    };
    client
        .Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            AUDIO_BUFFER,
            0,
            &wfx.Format,
            None,
        )
        .map_err(hr("audio Initialize"))?;
    let event = Event(CreateEventW(None, false, false, None).map_err(hr("CreateEvent"))?);
    client.SetEventHandle(event.0).map_err(hr("SetEventHandle"))?;
    *lock(&sh.audio_event) = event.0 .0 as isize;
    let _reg = EventReg(sh);
    let size = client.GetBufferSize().map_err(hr("GetBufferSize"))?;
    let render: IAudioRenderClient = client.GetService().map_err(hr("render client"))?;
    let clock: IAudioClock = client.GetService().map_err(hr("audio clock"))?;
    let freq = client_freq(&clock)?;

    let mut src = AudioSource {
        reader,
        channels: channels as usize,
        rate: rate as i64,
        fifo: VecDeque::new(),
        in_pass: 0,
        ended: false,
        empty_passes: 0,
    };
    // decode the first buffer while the video opens (the decoder loads on the first read)
    while src.fifo.len() < size as usize * src.channels && !src.ended && !sh.stopped() {
        src.produce(sh)?;
    }
    // start together with the first picture (the loop length is known by then)
    while !sh.first.load(Ordering::Acquire) {
        if sh.stopped() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    fill(sh, &mut src, &render, size)?;
    client.Start().map_err(hr("audio Start"))?;
    let result = (|| {
        loop {
            WaitForSingleObject(event.0, 100);
            if sh.stopped() {
                return Ok(());
            }
            let (mut pos, mut _qpc) = (0u64, 0u64);
            clock.GetPosition(&mut pos, Some(&mut _qpc)).map_err(hr("audio position"))?;
            let t = (pos as i128 * SEC as i128 / freq as i128) as i64;
            {
                let mut c = lock(&sh.clock);
                c.audio_pos = t;
                c.audio_at = Some(Instant::now());
            }
            let pad = client.GetCurrentPadding().map_err(hr("audio padding"))?;
            if size > pad {
                fill(sh, &mut src, &render, size - pad)?;
            }
        }
    })();
    let _ = client.Stop();
    result
}

unsafe fn client_freq(clock: &IAudioClock) -> Result<u64, String> {
    match clock.GetFrequency() {
        Ok(f) if f > 0 => Ok(f),
        Ok(_) => Err("audio clock: no frequency".into()),
        Err(e) => Err(format!("audio clock: {e}")),
    }
}

unsafe fn fill(sh: &Shared, src: &mut AudioSource, render: &IAudioRenderClient, frames: u32) -> Result<(), String> {
    let need = frames as usize * src.channels;
    while src.fifo.len() < need {
        if sh.stopped() {
            return Ok(());
        }
        src.produce(sh)?;
    }
    let p = render.GetBuffer(frames).map_err(hr("audio GetBuffer"))?;
    if p.is_null() {
        return Err("audio GetBuffer: no buffer".into());
    }
    let out = std::slice::from_raw_parts_mut(p as *mut f32, need);
    let vol = sh.volume();
    for (o, s) in out.iter_mut().zip(src.fifo.drain(..need)) {
        *o = s * vol;
    }
    render.ReleaseBuffer(frames, 0).map_err(hr("audio ReleaseBuffer"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swizzles_bgrx() {
        let src = [10u8, 20, 30, 0, 1, 2, 3, 99];
        let mut dst = [0u8; 8];
        bgrx_to_rgba(&src, &mut dst);
        assert_eq!(dst, [30, 20, 10, 255, 3, 2, 1, 255]);
    }

    #[test]
    fn crops_and_flips() {
        // 3x2 picture, bottom-up (negative pitch), visible area 2x1 at (1,1)
        let fmt = Format { width: 3, height: 2, stride: -12, x: 1, y: 1, w: 2, h: 1, rgba: false };
        let mut mem = [0u8; 24];
        // memory row 0 is the bottom row (y = 1); pixel (1,1) = B1 G1 R1
        mem[4..8].copy_from_slice(&[1, 2, 3, 0]);
        mem[8..12].copy_from_slice(&[4, 5, 6, 0]);
        let mut out = [0u8; 8];
        unsafe { convert(mem.as_ptr().add(12), -12, &fmt, false, &mut out) };
        assert_eq!(out, [3, 2, 1, 255, 6, 5, 4, 255]);
    }

    #[test]
    fn clock_is_monotonic_and_survives_audio_loss() {
        let mut c = Clock { audio: true, wall_start: None, audio_pos: 0, audio_at: None, last: 0 };
        assert_eq!(c.now(), 0);
        c.audio_pos = 5 * SEC;
        c.audio_at = Some(Instant::now());
        let a = c.now();
        assert!((5 * SEC..5 * SEC + MAX_EXTRAPOLATE + 1).contains(&a));
        c.audio_pos = 4 * SEC; // device jitter backwards: the clock holds
        assert!(c.now() >= a);
        c.audio_lost(true);
        assert!(!c.audio);
        let b = c.now();
        assert!(b >= a && b < a + SEC);
    }

    #[test]
    fn player_is_send() {
        fn send<T: Send + Sync>() {}
        send::<Player>();
        send::<Frame>();
    }

    #[test]
    fn missing_file_is_an_error() {
        assert!(Player::open("Z:\\nope\\missing.mp4", None, 0.5).is_err());
    }
}
