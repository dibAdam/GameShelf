//! Opening and closing a player many times leaves no threads, handles or memory behind.
//! (A test binary of its own so nothing else runs in the process while it counts.)

mod common;

use common::{cached, skip, wait_until};
use gs_trailers::{live_threads, Player};
use std::time::Duration;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

fn handles() -> u32 {
    let mut n = 0;
    // SAFETY: plain query of this process.
    unsafe {
        let _ = GetProcessHandleCount(GetCurrentProcess(), &mut n);
    }
    n
}

fn private_bytes() -> usize {
    let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
    // SAFETY: the struct is the size passed.
    unsafe {
        let _ = GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        );
    }
    c.PrivateUsage
}

fn cycle(v: &str, a: &str, i: usize) {
    let mut p = Player::open(v, Some(a), 0.0).unwrap();
    // every other one is closed while it is still opening
    if i.is_multiple_of(2) {
        assert!(wait_until(Duration::from_secs(5), || p.first_frame_ready()), "no first picture");
        let mut got = 0;
        wait_until(Duration::from_secs(2), || {
            if let Some(f) = p.take_frame() {
                got += 1;
                p.recycle(f);
            }
            got >= 3
        });
        assert!(got >= 3);
    }
    assert_eq!(p.failed(), None);
    drop(p);
    assert!(wait_until(Duration::from_secs(3), || live_threads() == 0), "threads left running");
}

#[test]
fn open_close_50_times() {
    let Some((v, a)) = cached() else { return skip("open_close_50_times") };
    let cycles: usize = std::env::var("GS_LEAK_CYCLES").ok().and_then(|s| s.parse().ok()).unwrap_or(50);
    // warm up: DLLs, Media Foundation's and the audio engine's one-time allocations
    for i in 0..4 {
        cycle(&v, &a, i);
    }
    let (h0, m0) = (handles(), private_bytes());
    let mut half = (h0, m0);
    for i in 0..cycles {
        cycle(&v, &a, i);
        if (i + 1) % 25 == 0 {
            eprintln!("after {:3}: handles {}, private bytes {:.1} MB", i + 1, handles(), private_bytes() as f64 / 1048576.0);
        }
        if i + 1 == cycles / 2 {
            half = (handles(), private_bytes());
        }
    }
    let (h1, m1) = (handles(), private_bytes());
    eprintln!("handles {h0} -> {h1}, private bytes {:.1} MB -> {:.1} MB", m0 as f64 / 1048576.0, m1 as f64 / 1048576.0);
    assert!(h1 <= h0 + 20, "handles grew from {h0} to {h1}");
    // Media Foundation, the audio engine and the graphics driver keep some memory cached: it levels off at
    // about +30 MB (measured over 200 cycles: 83, 107, 91, 111, 92, 108, 109, 111 MB every 25), it does not grow
    assert!(m1 <= m0 + 48 * 1024 * 1024, "memory grew from {m0} to {m1}");
    // no handle is kept per player
    assert!(h1 <= half.0 + 10, "handles grew from {} to {h1} in the second half", half.0);
}
