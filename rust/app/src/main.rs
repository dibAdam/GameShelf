//! GameShelf version 3: the console-style game launcher, rebuilt in Rust.
//!
//! The same program file also runs the helper modes version 2 had (watching a running game, the background
//! helper, start-up, settings from the tray, the admin delete step, and the self-tests), chosen by its
//! command line in the same order as version 2's Program.Main.
#![windows_subsystem = "windows"]

mod sys;
mod ui;

use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;

fn arg_after<'a>(args: &'a [String], flag: &str, n: usize) -> Option<&'a str> {
    let i = args.iter().position(|a| a == flag)?;
    args.get(i + n).map(|s| s.as_str())
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let _ = std::fs::create_dir_all(gs_core::store::dir());
    let _ = std::fs::create_dir_all(gs_core::store::art_dir());
    std::panic::set_hook(Box::new(|info| {
        gs_core::log::error(&format!("panic: {info}"));
    }));

    if has(&args, "--scan-only") {
        return gs_scan::scan_only_cli();
    }
    if has(&args, "--fetch-info") {
        return gs_scan::fetch_info_cli();
    }
    if has(&args, "--ds4-health") {
        return gs_ds4::cli::ds4_health_cli(&args);
    }
    if has(&args, "--ds4-test") {
        return gs_ds4::cli::ds4_test_cli(&args);
    }
    if has(&args, "--boost-test") {
        return match arg_after(&args, "--boost-test", 1) {
            Some(r) => gs_boost::boost_test_cli(r),
            None => 1,
        };
    }
    if has(&args, "--undo-system-changes") {
        return gs_boost::undo_cli();
    }
    if let Some(list) = arg_after(&args, "--elevated-delete", 1) {
        return gs_uninstall::elevated_delete(list);
    }
    if let Some(report) = arg_after(&args, "--uninstall-plan", 1) {
        return gs_uninstall::selftest::dry_run(report);
    }
    if let (Some(report), Some(work)) = (arg_after(&args, "--uninstall-selftest", 1), arg_after(&args, "--uninstall-selftest", 2)) {
        return gs_uninstall::selftest::run(report, work);
    }
    if let Some(out) = arg_after(&args, "--sound-selftest", 1) {
        return gs_sound::sound_selftest_cli(out);
    }
    if arg_after(&args, "--set-mode", 2).is_some() {
        return gs_ds4::cli::set_mode_cli(&args);
    }
    if arg_after(&args, "--watch", 1).is_some() {
        return gs_ds4::cli::watch_cli(&args, gs_boost::end_game);
    }
    if has(&args, "--background") {
        return gs_ds4::cli::background_cli();
    }
    if has(&args, "--startup") {
        return gs_ds4::cli::startup_cli();
    }
    if arg_after(&args, "--set-setting", 2).is_some() {
        return gs_ds4::cli::set_setting_cli(&args);
    }

    let snapshot = arg_after(&args, "--snapshot", 1).map(str::to_string);
    let snap_menu = if has(&args, "--menu") {
        Some(match arg_after(&args, "--menu", 1) {
            Some(m) if !m.starts_with("--") => m.to_string(),
            _ => "options".to_string(),
        })
    } else {
        None
    };
    let returned = arg_after(&args, "--returned", 1).map(str::to_string);

    // one window at a time: a second start brings the open one to the front
    if snapshot.is_none() {
        // SAFETY: a named mutex owned by this process until it exits (the handle is never closed).
        let m = unsafe { CreateMutexW(None, true, w!("GameShelf.SingleInstance.v1")) };
        // SAFETY: reads this thread's last error, set by CreateMutexW.
        let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already {
            gs_ds4::agent::activate_existing();
            return 0;
        }
        // keep the handle (and so the mutex) for the life of the process
        std::mem::forget(m);
    }

    let icon = load_icon();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("GameShelf")
        .with_app_id("GameShelf")
        .with_fullscreen(true)
        .with_min_inner_size([640.0, 360.0])
        .with_inner_size([1600.0, 900.0]);
    if snapshot.is_some() {
        // snapshots are always 1920x1080, like version 2's
        viewport = viewport.with_fullscreen(false).with_decorations(false).with_inner_size([1920.0, 1080.0]);
    }
    if let Some(i) = icon {
        viewport = viewport.with_icon(std::sync::Arc::new(i));
    }
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let r = eframe::run_native(
        "GameShelf",
        options,
        Box::new(move |cc| {
            let app = ui::App::new(cc, snapshot, snap_menu, returned);
            Ok(Box::new(ui::Shell { app }))
        }),
    );
    if let Err(e) = r {
        gs_core::log::error(&format!("window: {e}"));
        return 1;
    }
    0
}

/// The window icon, from the icon built into the program.
fn load_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../../../app.ico");
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Ico).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::IconData { rgba: img.into_raw(), width: w, height: h })
}
