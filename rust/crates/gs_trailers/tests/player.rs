//! The player against real trailers from the cache (skipped when there are none). Audio plays at volume 0.

mod common;

use common::{cached, shortened, skip, wait_until};
use gs_trailers::{Options, Player};
use std::time::{Duration, Instant};

fn check_frame(f: &gs_trailers::Frame) {
    assert!(f.width >= 320 && f.height >= 180, "{}x{}", f.width, f.height);
    assert_eq!(f.rgba.len(), f.width as usize * f.height as usize * 4);
    assert!(f.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255), "not opaque");
}

/// Plays for `secs` taking pictures at ~60 Hz; returns (pictures, distinct-looking pictures).
fn run(p: &mut Player, secs: f64) -> (u64, u64) {
    let t = Instant::now();
    let (mut n, mut distinct, mut last_sum) = (0, 0, u64::MAX);
    while t.elapsed().as_secs_f64() < secs {
        assert_eq!(p.failed(), None);
        if let Some(f) = p.take_frame() {
            assert_eq!(f.rgba.len(), f.width as usize * f.height as usize * 4);
            n += 1;
            let sum: u64 = f.rgba.iter().step_by(4099).map(|&b| b as u64).sum();
            if sum != last_sum {
                distinct += 1;
            }
            last_sum = sum;
            p.recycle(f);
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    (n, distinct)
}

#[test]
fn plays_in_real_time_with_audio_clock() {
    let Some((v, a)) = cached() else { return skip("plays_in_real_time_with_audio_clock") };
    let mut p = Player::open(&v, Some(&a), 0.0).unwrap();
    assert!(wait_until(Duration::from_secs(5), || p.first_frame_ready()), "no first picture");
    let first = p.take_frame().expect("first picture is handed out at once");
    check_frame(&first);
    let s0 = p.stats();
    let (n, distinct) = run(&mut p, 3.0);
    let s = p.stats();
    assert!(s.audio, "audio should drive the clock");
    assert!(s.loop_len > 30 * 10_000_000, "loop length {}", s.loop_len);
    let clock = (s.clock - s0.clock) as f64 / 1e7;
    assert!((2.5..3.3).contains(&clock), "the clock moved {clock} s in 3 s");
    // 30 or 60 fps trailers; the 60 Hz loop sees at least 25 new pictures a second
    assert!(n >= 70, "only {n} pictures in 3 s");
    assert!(distinct >= n * 8 / 10, "{distinct} of {n} pictures differ");
}

#[test]
fn wall_clock_without_audio_and_volume_changes() {
    let Some((v, _)) = cached() else { return skip("wall_clock_without_audio") };
    let mut p = Player::open(&v, None, 0.5).unwrap();
    p.set_volume(2.0);
    p.set_volume(f32::NAN);
    assert!(wait_until(Duration::from_secs(5), || p.first_frame_ready()));
    let (n, _) = run(&mut p, 2.0);
    let s = p.stats();
    assert!(!s.audio);
    assert!(n >= 45, "only {n} pictures in 2 s");
    assert!((1.7..2.4).contains(&(s.clock as f64 / 1e7)), "clock {}", s.clock);
}

#[test]
fn loops_seamlessly_with_audio() {
    let Some((v, a)) = cached() else { return skip("loops_seamlessly_with_audio") };
    // a 6 s trailer (2 chunks) loops twice in 13 s
    let (sv, sa) = (shortened(&v, 2, "loop.mp4"), shortened(&a, 2, "loop.m4a"));
    let mut p = Player::open(&sv, Some(&sa), 0.0).unwrap();
    assert!(wait_until(Duration::from_secs(5), || p.first_frame_ready()));
    let len = p.stats().loop_len as f64 / 1e7;
    assert!((5.5..6.5).contains(&len), "loop length {len}");
    // count pictures per second: no stall around the loop points
    let mut per_sec = Vec::new();
    for _ in 0..13 {
        per_sec.push(run(&mut p, 1.0).0);
    }
    let s = p.stats();
    assert!(s.audio, "audio clock lost");
    assert!(s.loops >= 2, "loops {}", s.loops);
    // (the first second includes the audio device starting)
    assert!(per_sec[1..].iter().all(|&n| n >= 24), "pictures per second {per_sec:?}");
    let clock = s.clock as f64 / 1e7;
    assert!((12.0..14.0).contains(&clock), "clock {clock}");
    drop(p);
    // (the threads finish on their own; the leak test checks that in a process of its own)
    std::thread::sleep(Duration::from_millis(200));
    let _ = std::fs::remove_file(sv);
    let _ = std::fs::remove_file(sa);
}

#[test]
fn decodes_fast_in_software_and_hardware() {
    let Some((v, _)) = cached() else { return skip("decodes_fast") };
    let short = shortened(&v, 1, "fast.mp4");
    for hardware in [true, false] {
        let mut p = Player::open_with(&short, None, 0.0, Options { hardware, unpaced: true }).unwrap();
        let t = Instant::now();
        let mut n = 0;
        let mut size = (0, 0);
        // a 3 s chunk, looped: at least 3 passes
        while p.stats().loops < 3 && t.elapsed() < Duration::from_secs(20) {
            assert_eq!(p.failed(), None);
            match p.take_frame() {
                Some(f) => {
                    size = (f.width, f.height);
                    n += 1;
                    p.recycle(f);
                }
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        let s = p.stats();
        eprintln!("hardware requested {hardware}: used {} {}x{} {:.0} pictures/s", s.hardware, size.0, size.1, n as f64 / t.elapsed().as_secs_f64());
        assert!(s.loops >= 3, "did not loop");
        assert!(!hardware || s.hardware || std::env::var("GS_NO_GPU").is_ok(), "hardware decoding not used");
        assert!(!s.hardware || hardware);
        assert!(s.decoded >= 3 * 80, "decoded {}", s.decoded);
    }
    let _ = std::fs::remove_file(short);
}

#[test]
fn bad_files_fail_cleanly() {
    let path = std::env::temp_dir().join(format!("gs_trailers_bad_{}.mp4", std::process::id()));
    std::fs::write(&path, b"this is not a video file at all").unwrap();
    let p = Player::open(path.to_str().unwrap(), Some("Z:\\missing.m4a"), 0.5).unwrap();
    assert!(wait_until(Duration::from_secs(5), || p.failed().is_some()), "no error");
    assert!(!p.first_frame_ready());
    drop(p);
    let _ = std::fs::remove_file(path);
    assert!(Player::open("Z:\\missing.mp4", None, 0.5).is_err());
}

#[test]
fn drop_while_opening_returns_at_once() {
    let Some((v, a)) = cached() else { return skip("drop_while_opening") };
    for _ in 0..5 {
        let p = Player::open(&v, Some(&a), 0.0).unwrap();
        let t = Instant::now();
        drop(p);
        assert!(t.elapsed() < Duration::from_millis(5));
    }
}
