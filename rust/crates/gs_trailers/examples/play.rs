//! Plays a trailer for a few seconds the way the UI does (takes pictures at 60 Hz) and prints the decode rate
//! and the CPU time used.
//!
//! cargo run -p gs_trailers --release --example play -- <video.mp4> [audio.m4a] [--secs 5] [--sw] [--fast] [--vol 0.3]
//!   --sw    software decoding only
//!   --fast  decode as fast as possible (no clock, no audio): the decoder's top speed

use gs_trailers::{live_threads, Options, Player};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

fn cpu_time() -> Duration {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: plain query of this process.
    unsafe {
        let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
    }
    let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
    Duration::from_nanos((t(k) + t(u)) * 100)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut video, mut audio, mut secs, mut opt, mut vol) = (None, None, 5.0f64, Options::default(), 0.3f32);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--sw" => opt.hardware = false,
            "--fast" => opt.unpaced = true,
            "--secs" => secs = args.next().and_then(|s| s.parse().ok()).unwrap_or(5.0),
            "--vol" => vol = args.next().and_then(|s| s.parse().ok()).unwrap_or(0.3),
            _ if video.is_none() => video = Some(a),
            _ => audio = Some(a),
        }
    }
    let Some(video) = video else {
        eprintln!("usage: play <video.mp4> [audio.m4a] [--secs 5] [--sw] [--fast] [--vol 0.3]");
        return;
    };
    let cpu0 = cpu_time();
    let t0 = Instant::now();
    let mut p = match Player::open_with(&video, audio.as_deref(), vol, opt) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("open failed: {e}");
            return;
        }
    };
    let mut first: Option<(Duration, Duration)> = None;
    let (mut frames, mut size) = (0u64, (0, 0));
    while t0.elapsed().as_secs_f64() < secs {
        if let Some(e) = p.failed() {
            eprintln!("failed: {e}");
            break;
        }
        while let Some(f) = p.take_frame() {
            if first.is_none() {
                first = Some((t0.elapsed(), cpu_time()));
            }
            frames += 1;
            size = (f.width, f.height);
            assert_eq!(f.rgba.len(), f.width as usize * f.height as usize * 4);
            p.recycle(f);
            if !opt.unpaced {
                break;
            }
        }
        if !opt.unpaced {
            std::thread::sleep(Duration::from_millis(16));
        }
    }
    let wall = t0.elapsed();
    let cpu = cpu_time();
    let s = p.stats();
    let d0 = Instant::now();
    drop(p);
    let drop_time = d0.elapsed();
    while live_threads() > 0 && d0.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let shutdown = d0.elapsed();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let (first_at, first_cpu) = first.unwrap_or((wall, cpu));
    let steady_wall = (wall - first_at).as_secs_f64().max(0.001);
    let steady_cpu = (cpu - first_cpu).as_secs_f64();
    println!("picture         {}x{}", size.0, size.1);
    println!("decoder         {}", if s.hardware { "hardware (DXVA)" } else { "software" });
    println!("audio clock     {}", s.audio);
    println!("first picture   {:.0} ms (CPU for opening {:.0} ms)", first_at.as_secs_f64() * 1000.0, (first_cpu - cpu0).as_secs_f64() * 1000.0);
    println!("pictures taken  {frames} in {:.2} s = {:.1} /s", wall.as_secs_f64(), frames as f64 / wall.as_secs_f64());
    println!("decoded         {} ({:.1} /s), late/replaced {}", s.decoded, s.decoded as f64 / steady_wall, s.dropped);
    println!("loops           {}  (loop length {:.3} s)", s.loops, s.loop_len as f64 / 1e7);
    println!(
        "CPU while playing {:.0} ms in {:.2} s = {:.1}% of one core ({:.2}% of the machine)",
        steady_cpu * 1000.0,
        steady_wall,
        100.0 * steady_cpu / steady_wall,
        100.0 * steady_cpu / steady_wall / threads
    );
    println!("drop returned in {:.2} ms, threads gone after {:.1} ms", drop_time.as_secs_f64() * 1000.0, shutdown.as_secs_f64() * 1000.0);
}
