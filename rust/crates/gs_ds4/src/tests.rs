//! Checks against version 2: testdata/v2_expected.txt was written by a small C# program that contains
//! Controller.cs's Crc32 / report building / battery parsing and Background.cs's Shortcuts class verbatim,
//! compiled with .NET Framework 4.8 (so `Keys.ToString()` is the real one).

use crate::controller::{battery_from_report, crc32, lightbar_report, pulse_speeds};
use crate::ds4::{parse_health, parse_status, profile_text, Ds4Health, Ds4Status};
use crate::shortcuts::{key_text, pad_mask, pad_text};
use chrono::NaiveDate;

const EXPECTED: &str = include_str!("testdata/v2_expected.txt");

fn expected(key: &str) -> &'static str {
    let prefix = format!("{key}=");
    EXPECTED
        .lines()
        .find_map(|l| l.strip_prefix(prefix.as_str()))
        .unwrap_or_else(|| panic!("no expected value for {key}"))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn crc32_matches_v2() {
    assert_eq!(format!("{:08x}", crc32(b"123456789")), expected("crc123456789"));
    assert_eq!(format!("{:08x}", crc32(b"")), expected("crcempty"));
}

#[test]
fn bluetooth_reports_match_v2() {
    for c in [[0u8, 0, 0], [255, 0, 0], [0, 255, 0], [0, 0, 255], [18, 52, 86], [255, 255, 255]] {
        let rep = lightbar_report(547, 547, c[0], c[1], c[2]);
        assert_eq!(rep.len(), 78);
        assert_eq!(hex(&rep), expected(&format!("bt {},{},{}", c[0], c[1], c[2])));
    }
}

#[test]
fn usb_reports_match_v2() {
    assert_eq!(hex(&lightbar_report(64, 32, 18, 52, 86)), expected("usb64 18,52,86"));
    assert_eq!(hex(&lightbar_report(64, 16, 1, 2, 3)), expected("usb16 1,2,3"));
    assert_eq!(hex(&lightbar_report(64, 40, 1, 2, 3)), expected("usb40 1,2,3"));
}

fn batt_text(r: Option<(i32, bool)>) -> String {
    match r {
        Some((b, c)) => format!("{b},{}", if c { "True" } else { "False" }),
        None => "none".into(),
    }
}

#[test]
fn battery_matches_v2() {
    for lvl in 0u8..32 {
        let mut bt = [0u8; 64];
        bt[0] = 0x11;
        bt[32] = lvl;
        assert_eq!(batt_text(battery_from_report(&bt, 78, true)), expected(&format!("batt bt11 {lvl}")));
        let mut usb = [0u8; 64];
        usb[0] = 0x01;
        usb[30] = lvl;
        assert_eq!(batt_text(battery_from_report(&usb, 64, false)), expected(&format!("batt usb {lvl}")));
    }
    let mut usb = [0u8; 64];
    usb[0] = 0x01;
    usb[30] = 5;
    assert_eq!(batt_text(battery_from_report(&usb, 64, true)), expected("batt usb-on-bt"));
    let mut short = [0u8; 64];
    short[0] = 0x11;
    short[32] = 5;
    assert_eq!(batt_text(battery_from_report(&short, 20, true)), expected("batt short"));
    assert_eq!(battery_from_report(&[], 0, false), None);
}

#[test]
fn pad_text_matches_v2() {
    for m in [0, 0x400, 0x430, 0x1000 | 0x8000, 0xFFFF, 0x0F, 0x300 | 0xC0] {
        assert_eq!(format!("{}|mask(524287)", pad_text(m)), expected(&format!("pad {m}")));
    }
    let line = EXPECTED.lines().find(|l| l.starts_with("padmask ")).unwrap();
    assert_eq!(format!("padmask {} {}", pad_mask(0x7FFFF), pad_mask(0x0800)), line);
}

#[test]
fn key_text_matches_v2() {
    for vk in 0..256 {
        assert_eq!(key_text(vk, 0), expected(&format!("key {vk}")), "vk {vk}");
    }
    for m in [1, 2, 3, 4, 8, 15, 0x4000] {
        assert_eq!(key_text(0x47, m), expected(&format!("mods {m}")));
    }
    assert_eq!(key_text(300, 0), "300");
}

#[test]
fn pulse_speeds_like_v2() {
    // (ushort)(0.45 * 0.6 * 65535) = 17694, (ushort)(0.45 * 65535) = 29490
    assert_eq!(pulse_speeds(0.45), (17694, 29490));
    assert_eq!(pulse_speeds(0.35), (13762, 22937));
    assert_eq!(pulse_speeds(0.0), (0, 0));
}

fn t(h: u32, m: u32, s: u32) -> chrono::NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 12).unwrap().and_hms_opt(h, m, s).unwrap()
}

#[test]
fn health_from_log() {
    let mut h = Ds4Health::default();
    let log = "\u{FEFF}2026-12-12 03:00:00.0000|INFO|DS4Windows version 3.5\r\n\
               2026-12-12 03:24:15.9949|INFO|Associated input controller #1 (DS4 v.1) to virtual X360 Controller in output slot #1\r\n\
               2026-12-12 03:30:00.0000|ERROR|ViGEm Device Plugin Failed\r\n\
               2026-12-12 03:30:10.0000|INFO|Stopped DS4Windows\r\n";
    parse_health(log, &mut h);
    assert!(h.stopped_after_error);
    assert_eq!(h.last_good_plug, Some(t(3, 24, 15)));

    // stopped 15 s or more after the error: the user pressed Stop
    parse_health(&log.replace("03:30:10", "03:30:15"), &mut h);
    assert!(!h.stopped_after_error);

    // started again afterwards
    let again = format!("{log}2026-12-12 03:31:00.0000|INFO|Starting...\r\n");
    parse_health(&again, &mut h);
    assert!(!h.stopped_after_error);

    // stopped without any error, short or unparsable lines ignored
    parse_health("short\n2026-12-12 03:30:10.0000|INFO|Stopped DS4Windows\nnot a date at all, Stopped DS4Windows\n", &mut h);
    assert!(!h.stopped_after_error);
    assert_eq!(h.last_good_plug, None);
}

#[test]
fn status_from_log() {
    let log = "2026-12-12 03:00:00.0000|INFO|Starting...\r\n\
               2026-12-12 03:00:01.0000|INFO|Found Controller: 00:11:22:33:44:55 (BT) (DS4 v.1)\r\n\
               2026-12-12 03:00:02.0000|INFO|Controller 1 is using Profile \"PS4Mode\". Battery level is 50%\r\n";
    let mut s = Ds4Status { installed: true, running: true, ..Default::default() };
    parse_status(log, &mut s);
    assert!(s.connected && s.wireless);
    assert_eq!(s.profile.as_deref(), Some("PS4Mode"));

    let mut s = Ds4Status { installed: true, running: false, ..Default::default() };
    parse_status(log, &mut s);
    assert!(!s.connected);

    let lost = format!("{log}2026-12-12 03:10:00.0000|INFO|Controller 1 was removed or lost connection\r\n");
    let mut s = Ds4Status { installed: true, running: true, ..Default::default() };
    parse_status(&lost, &mut s);
    assert!(!s.connected);
    assert_eq!(s.profile.as_deref(), Some("PS4Mode"));

    let restarted = format!("{lost}2026-12-12 03:11:00.0000|INFO|Starting...\r\n");
    let mut s = Ds4Status { installed: true, running: true, ..Default::default() };
    parse_status(&restarted, &mut s);
    assert_eq!(s.profile, None);
}

#[test]
fn ps4_profile_text() {
    let x = "<a><OutputContDevice>X360</OutputContDevice><b/><OutputContDevice></OutputContDevice></a>";
    assert_eq!(profile_text(x), "<a><OutputContDevice>DS4</OutputContDevice><b/><OutputContDevice>DS4</OutputContDevice></a>");
}

#[test]
fn startup_value() {
    assert_eq!(crate::startup::command_line(r"C:\Apps\GameShelf.exe"), r#""C:\Apps\GameShelf.exe" --startup"#);
}

#[test]
fn tray_tooltip() {
    let mut lib = gs_core::LibraryData::default();
    assert_eq!(crate::agent::tray_text(&lib), "GameShelf");
    lib.pad_shortcut = 0x400 | 0x10;
    lib.key_shortcut = 0x47;
    lib.key_mods = 2 | 1;
    assert_eq!(crate::agent::tray_text(&lib), "GameShelf \u{2014} PS button + Options or Ctrl + Alt + G");
    lib.pad_shortcut = 0xFFFF;
    let t = crate::agent::tray_text(&lib);
    assert_eq!(t.encode_utf16().count(), 63);
    assert!(t.starts_with("GameShelf \u{2014} PS button + Share + Options + L1"));
}

#[test]
fn watch_names_rules() {
    let dir = std::env::temp_dir().join(format!("gs_ds4_watch_{}", std::process::id()));
    let sub = dir.join("bin");
    std::fs::create_dir_all(&sub).unwrap();
    let big = vec![0u8; 40 * 1024];
    std::fs::write(dir.join("Game.exe"), &big).unwrap();
    std::fs::write(sub.join("game.exe"), &big).unwrap(); // same name, other case: once
    std::fs::write(sub.join("Tool.exe"), &big).unwrap();
    std::fs::write(sub.join("GameShelf.exe"), &big).unwrap(); // never watched
    std::fs::write(sub.join("UnityCrashHandler64.exe"), &big).unwrap(); // excluded by name
    std::fs::write(sub.join("tiny.exe"), [0u8; 10]).unwrap(); // too small

    let g = gs_core::GameEntry {
        launch_target: Some(r"D:\Elsewhere\Launcher.EXE".into()),
        install_dir: Some(dir.to_string_lossy().into_owned()),
        source: Some("PC".into()),
        ..Default::default()
    };
    let mut names = crate::runner::watch_names(&g);
    names.sort_by_key(|n| n.to_lowercase());
    assert_eq!(names, vec!["Game", "Launcher", "Tool"]);

    let riot = gs_core::GameEntry { source: Some("Riot".into()), ..g.clone() };
    assert!(!crate::runner::watch_names(&riot).iter().any(|n| n == "Launcher"));

    let uri = gs_core::GameEntry { launch_target: Some("steam://rungameid/1".into()), install_dir: None, ..g };
    assert!(crate::runner::watch_names(&uri).is_empty());
    assert!(!crate::runner::any_running(&[]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn os_error_text() {
    let e = std::io::Error::from_raw_os_error(2);
    let m = crate::win32::error_message(&e);
    assert!(!m.contains("os error"), "{m}");
    assert!(!m.is_empty());
}

#[test]
fn playing_marker() {
    // nothing else on this PC holds it (only GameShelf 3.1.3+ makes it, while a game runs)
    if crate::agent::game_playing() {
        return;
    }
    let a = crate::agent::Playing::begin();
    assert!(crate::agent::game_playing());
    let b = crate::agent::Playing::begin(); // the watcher taking over from GameShelf
    drop(a);
    assert!(crate::agent::game_playing());
    drop(b);
    assert!(!crate::agent::game_playing());
}

#[test]
fn shortcuts_in_games_defaults_off() {
    // a library.json written before the setting existed
    let p = std::env::temp_dir().join(format!("gs-old-lib-{}.json", std::process::id()));
    std::fs::write(&p, r#"{"PadShortcut":1040}"#).unwrap();
    let lib = gs_core::store::load_from(&p);
    let _ = std::fs::remove_file(&p);
    assert_eq!(lib.pad_shortcut, 1040);
    assert!(!lib.shortcuts_in_games);
    assert!(!gs_core::LibraryData::default().shortcuts_in_games);
}
