//! Starts the background helper on a thread for a moment, then stops it through the quit event.
use gs_ds4::agent;
use std::time::{Duration, Instant};

fn main() {
    assert!(!agent::is_running(), "a helper is already running");
    let t = std::thread::spawn(agent::run);
    let start = Instant::now();
    while !agent::is_running() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("running after start: {} ({} ms)", agent::is_running(), start.elapsed().as_millis());
    // a second helper must return at once
    let second = Instant::now();
    println!("second run() -> {} in {} ms", agent::run(), second.elapsed().as_millis());
    std::thread::sleep(Duration::from_millis(1500));
    println!("status file: {:?}", std::fs::read_to_string(agent::status_file()));
    let s = Instant::now();
    agent::stop();
    println!("running after stop: {} ({} ms)", agent::is_running(), s.elapsed().as_millis());
    println!("thread result: {:?}", t.join());
}
