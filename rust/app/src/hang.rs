//! Finds out what freezes the window. The UI thread says what it's doing (`at`) and when a pass starts and
//! ends (`busy` / `idle`); a watchdog thread writes to error.log when one pass runs for more than `LIMIT`,
//! naming the step it was stuck in. That step names the function, so a freeze on someone's PC can be traced
//! from their log.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// A pass longer than this is a freeze worth logging.
const LIMIT: Duration = Duration::from_millis(700);

/// Milliseconds since `origin()` when the running pass started, 0 while the UI thread waits.
static STARTED: AtomicU64 = AtomicU64::new(0);
/// The watchdog already logged the running pass.
static LOGGED: AtomicBool = AtomicBool::new(false);
static WHERE: Mutex<&'static str> = Mutex::new("");

fn origin() -> Instant {
    static O: OnceLock<Instant> = OnceLock::new();
    *O.get_or_init(Instant::now)
}

fn now_ms() -> u64 {
    // never 0, which means "waiting"
    origin().elapsed().as_millis() as u64 + 1
}

/// Starts the watchdog. Call once, from the UI thread.
pub fn start() {
    origin();
    let _ = std::thread::Builder::new().name("hang watchdog".into()).spawn(|| loop {
        std::thread::sleep(Duration::from_millis(100));
        let s = STARTED.load(Ordering::Acquire);
        if s == 0 || LOGGED.load(Ordering::Acquire) {
            continue;
        }
        if now_ms().saturating_sub(s) >= LIMIT.as_millis() as u64 && !LOGGED.swap(true, Ordering::AcqRel) {
            gs_core::log::error(&format!("Window not responding, stuck in: {}", short(here())));
        }
    });
}

/// The UI thread starts a pass.
pub fn busy() {
    LOGGED.store(false, Ordering::Release);
    at("pass");
    STARTED.store(now_ms(), Ordering::Release);
}

/// The UI thread finished the pass and goes back to waiting.
pub fn idle() {
    let s = STARTED.swap(0, Ordering::AcqRel);
    if s != 0 && LOGGED.load(Ordering::Acquire) {
        let ms = now_ms().saturating_sub(s);
        gs_core::log::error(&format!("Window responding again after {:.1} s", ms as f64 / 1000.0));
    }
}

/// One turn of the window loop: `busy` now, `idle` when dropped.
pub struct Pass;

impl Pass {
    pub fn begin() -> Pass {
        busy();
        Pass
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        idle();
    }
}

/// Runs `f` without counting its time as a freeze: for a file picker, which waits for the user on purpose.
pub fn waiting_for_user<T>(f: impl FnOnce() -> T) -> T {
    let was = STARTED.swap(0, Ordering::AcqRel);
    let r = f();
    if was != 0 {
        LOGGED.store(false, Ordering::Release);
        STARTED.store(now_ms(), Ordering::Release);
    }
    r
}

/// What the UI thread is doing now.
pub fn at(step: &'static str) {
    if let Ok(mut w) = WHERE.lock() {
        *w = step;
    }
}

fn here() -> &'static str {
    WHERE.lock().map(|w| *w).unwrap_or("")
}

/// `gameshelf::ui::v2::<impl gameshelf::ui::App>::quiet_scan::{{closure}}` → `ui::v2::quiet_scan::{{closure}}`
fn short(s: &str) -> String {
    let s = s.strip_prefix("GameShelf::").or_else(|| s.strip_prefix("gameshelf::")).unwrap_or(s);
    let mut out = String::with_capacity(s.len());
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.replace("::::", "::")
}

#[cfg(test)]
mod t {
    #[test]
    fn short_names() {
        assert_eq!(super::short("GameShelf::ui::v2::<impl GameShelf::ui::App>::quiet_scan::{{closure}}"), "ui::v2::quiet_scan::{{closure}}");
        assert_eq!(super::short("tick: images"), "tick: images");
    }
}
