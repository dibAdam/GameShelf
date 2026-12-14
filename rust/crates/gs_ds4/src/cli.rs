//! GameShelf.exe's command-line modes that belong to this crate (from Program in version 2).
//! Each takes the whole argument list (without the program name) and returns the process exit code.
//! The app decides which mode applies, in version 2's order (see each function).

use chrono::Local;

use std::thread::sleep;
use std::time::Duration;

use crate::background::{agent, startup};
use crate::controller::Controller;
use crate::{ds4, runner, win32};

fn arg_after<'a>(args: &'a [String], flag: &str, n: usize) -> Option<&'a str> {
    let i = args.iter().position(|a| a == flag)?;
    args.get(i + n).map(|s| s.as_str())
}

/// .NET's bool.ToString().
fn tf(b: bool) -> &'static str {
    if b {
        "True"
    } else {
        "False"
    }
}

/// `--ds4-health <file>` (when args contain "--ds4-health"): writes
/// "stoppedAfterError=False lastGoodPlug=2026-12-12 04:06:30\r\n" from DS4Windows' log.
/// Version 2 crashed without the file argument; this returns 1.
pub fn ds4_health_cli(args: &[String]) -> i32 {
    let Some(file) = arg_after(args, "--ds4-health", 1) else { return 1 };
    let h = ds4::read_health();
    let gp = match h.last_good_plug {
        Some(t) => t.format("%Y-%m-%d %H:%M:%S").to_string(),
        None => "0001-01-01 00:00:00".into(),
    };
    let text = format!("stoppedAfterError={} lastGoodPlug={}\r\n", tf(h.stopped_after_error), gp);
    if let Err(e) = std::fs::write(file, text) {
        gs_core::log::err("Program.Main", &e);
    }
    0
}

/// `--ds4-test [report]` (when args contain "--ds4-test"): reads the battery and sets the light bar
/// red, green, then blue (2.5 s each), and writes what happened to the report
/// (default %LOCALAPPDATA%\GameShelf\ds4-test.txt).
pub fn ds4_test_cli(args: &[String]) -> i32 {
    let report = match arg_after(args, "--ds4-test", 1) {
        Some(r) => r.to_string(),
        None => gs_core::store::dir().join("ds4-test.txt").to_string_lossy().into_owned(),
    };
    let c = Controller::instance();
    let mut sb = String::new();
    c.refresh_battery();
    sb.push_str(&format!(
        "found={} bluetooth={} battery={} charging={}\r\n",
        tf(c.found()),
        tf(c.bluetooth()),
        c.battery(),
        tf(c.charging())
    ));
    for s in [[255u8, 0, 0], [0, 255, 0], [0, 0, 255]] {
        c.set_lightbar(s[0], s[1], s[2]);
        sleep(Duration::from_millis(2500));
        sb.push_str(&format!("light bar {},{},{} sent\r\n", s[0], s[1], s[2]));
    }
    let log = gs_core::store::dir().join("error.log");
    let errors = match std::fs::read(&log) {
        Ok(b) => {
            let text = String::from_utf8_lossy(&b).into_owned();
            text.lines().rev().take(3).filter(|l| l.contains("Controller")).count()
        }
        Err(_) => 0,
    };
    sb.push_str(&format!("errors: {errors}\r\n"));
    if let Err(e) = std::fs::write(&report, sb) {
        gs_core::log::err("Program.Ds4Test", &e);
    }
    0
}

/// `--set-mode <name part> <PS4|Xbox>` (when "--set-mode" is followed by two values): sets the controller
/// mode of every game whose name contains the text (case ignored). Returns how many games matched.
pub fn set_mode_cli(args: &[String]) -> i32 {
    let (Some(name_contains), Some(mode)) = (arg_after(args, "--set-mode", 1), arg_after(args, "--set-mode", 2)) else {
        return 0;
    };
    let mut lib = gs_core::store::load();
    let needle = name_contains.to_uppercase();
    let mut n = 0;
    for g in &mut lib.games {
        if g.name().to_uppercase().contains(&needle) {
            g.controller_mode = Some(if mode == "PS4" { "PS4" } else { "Xbox" }.into());
            n += 1;
        }
    }
    gs_core::store::save(&lib);
    n
}

/// `--watch <id>` (when "--watch" is followed by a value): runs while a game is being played, with no window.
/// When the game closes (none of its processes seen twice in a row, checked every 3 s) it records the play
/// session, puts the controller back in Xbox mode for a PS4-mode game, calls `end_game` (PcBoost.EndGame)
/// and reopens GameShelf with `--returned "<id>"`. Returns 1 for an unknown game, else 0.
pub fn watch_cli(args: &[String], end_game: impl Fn()) -> i32 {
    let Some(id) = arg_after(args, "--watch", 1) else { return 1 };
    watch(id, end_game)
}

/// The `--watch` mode for a game id.
pub fn watch(id: &str, end_game: impl Fn()) -> i32 {
    let lib = gs_core::store::load();
    let Some(g) = lib.game(id) else { return 1 };
    let _playing = agent::Playing::begin(); // the helper pauses the shortcuts while this lives
    let ps4 = g.is_ps4();
    let names = runner::watch_names(g);
    let began = Local::now();
    let mut misses = 0;
    while misses < 2 {
        sleep(Duration::from_millis(3000));
        if runner::any_running(&names) {
            misses = 0;
        } else {
            misses += 1;
        }
    }
    let mut lib2 = gs_core::store::load();
    if let Some(g2) = lib2.game_mut(id) {
        gs_core::record_session(g2, began);
        gs_core::store::save(&lib2);
    }
    if ps4 && ds4::installed() {
        ds4::set_mode(false);
    }
    end_game();
    if let Err(e) = win32::spawn(&gs_core::exe_path(), &format!("--returned \"{id}\"")) {
        gs_core::log::err("Program.Watch", &e);
    }
    0
}

/// `--startup` (checked after --watch and --background): runs from the Windows "Run" key when the user signs
/// in. Opens GameShelf for startup mode "Open", then runs the background helper here when it's wanted
/// (run in background, or startup mode "Hidden").
pub fn startup_cli() -> i32 {
    let lib = gs_core::store::load();
    if lib.startup_mode() == "Off" {
        return 0;
    }
    if lib.startup_mode() == "Open" {
        if let Err(e) = win32::spawn(&gs_core::exe_path(), "") {
            gs_core::log::err("Program.OnWindowsStartup", &e);
        }
    }
    if lib.run_in_background || lib.startup_mode() == "Hidden" {
        return agent::run();
    }
    0
}

/// `--background`: the background helper (Agent.Run).
pub fn background_cli() -> i32 {
    if std::env::args().any(|a| a == "--updated") {
        // started by the helper of the version before: wait (up to 10 s) for it to go
        agent::AFTER_UPDATE.store(true, std::sync::atomic::Ordering::Relaxed);
        for _ in 0..100 {
            if !agent::is_running() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    agent::run()
}

/// `--set-setting <name> <value>` (when "--set-setting" is followed by two values): StartupMode,
/// RunInBackground (1/true), PadShortcut, KeyShortcut, KeyMods or ShortcutsInGames (1/true). Saves the library and updates the
/// startup entry. 1 for an unknown name.
pub fn set_setting_cli(args: &[String]) -> i32 {
    let (Some(name), Some(value)) = (arg_after(args, "--set-setting", 1), arg_after(args, "--set-setting", 2)) else {
        return 1;
    };
    let mut lib = gs_core::store::load();
    let n: i32 = value.trim().parse().unwrap_or(0);
    match name {
        "StartupMode" => lib.startup_mode = Some(value.to_string()),
        "RunInBackground" => lib.run_in_background = value == "1" || value.eq_ignore_ascii_case("true"),
        "PadShortcut" => lib.pad_shortcut = n,
        "KeyShortcut" => lib.key_shortcut = n,
        "KeyMods" => lib.key_mods = n,
        "ShortcutsInGames" => lib.shortcuts_in_games = value == "1" || value.eq_ignore_ascii_case("true"),
        _ => return 1,
    }
    gs_core::store::save(&lib);
    startup::apply(&lib);
    0
}
