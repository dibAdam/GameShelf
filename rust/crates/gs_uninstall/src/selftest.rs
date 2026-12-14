//! The command-line test modes (UninstallerTest.cs):
//! * `--uninstall-plan <report>`: what Uninstall would do for every game in the library. Deletes nothing.
//! * `--uninstall-selftest <report> <work folder>`: runs the uninstall engine on a fake game built inside
//!   <work folder>. Nothing outside that folder is deleted (except the test's own save backups).

use crate::paths::{combine, dir_name, full};
use crate::save_backups;
use crate::uninstaller::{self as un, SpecialFolder};
use crate::win;
use gs_core::fmt::size;
use gs_core::{s, store, GameEntry, LibraryData};
use std::fs;
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

/// `--uninstall-plan <report>`: writes the plan for every game in the library. Returns the exit code.
pub fn dry_run(report: &str) -> i32 {
    let mut sb = String::new();
    let lib = store::load();
    let mut line = |t: String| {
        sb.push_str(&t);
        sb.push_str("\r\n");
    };
    for g in &lib.games {
        let sw = Instant::now();
        let p = un::plan(g, &lib);
        line(format!(
            "{}  [{}]  planned in {} ms",
            g.name(),
            s(&g.source),
            sw.elapsed().as_millis()
        ));
        if let Some(b) = &p.blocker {
            line(format!("   BLOCKED: {b}"));
            continue;
        }
        let run = match &p.run_exe {
            Some(x) => format!("  ({} {})", x, s(&p.run_args)),
            None => String::new(),
        };
        line(format!("   method: {}{}", s(&p.method), run));
        line(format!(
            "   game folder: {}  {} in {} files",
            p.game_dir.as_deref().unwrap_or("-"),
            size(p.game_bytes),
            p.game_files
        ));
        for l in &p.leftovers {
            line(format!("   leftover: {}  {}", l, size(un::size_of(l))));
        }
        for sc in &p.shortcuts {
            line(format!("   shortcut: {sc}"));
        }
        for k in &p.registry_keys {
            line(format!("   installed-apps entry: {k}"));
        }
        if let Some(m) = &p.epic_manifest {
            line(format!("   epic manifest: {m}"));
        }
    }
    match fs::write(report, sb.as_bytes()) {
        Ok(()) => 0,
        Err(e) => {
            gs_core::log::err("UninstallerTest.DryRun", &e);
            1
        }
    }
}

struct Log {
    text: String,
    bad: i32,
}

impl Log {
    fn check(&mut self, ok: bool, what: &str) {
        self.text.push_str(if ok { "PASS  " } else { "FAIL  " });
        self.text.push_str(what);
        self.text.push_str("\r\n");
        if !ok {
            self.bad += 1;
        }
    }
    fn line(&mut self, t: &str) {
        self.text.push_str(t);
        self.text.push_str("\r\n");
    }
}

fn file(p: &str, kb: usize) -> io::Result<String> {
    if let Some(d) = dir_name(p) {
        fs::create_dir_all(d)?;
    }
    fs::write(p, vec![0u8; kb * 1024])?;
    Ok(p.to_string())
}

fn wipe(dir: &str) {
    if Path::new(dir).is_dir() {
        let (mut f, mut n, mut a) = (0i64, 0i32, Vec::new());
        un::delete_tree(dir, &mut f, &mut n, &mut a, &mut |_| {});
    }
}

/// New in version 3: the work folder is emptied first, so it must not be a drive, a system or user folder,
/// a store folder or a link (version 2 deleted whatever folder it was given).
fn work_folder_problem(work: &str, prot: &[String]) -> Option<String> {
    if let Some(why) = un::safety_problem(work, &LibraryData::default(), None, prot) {
        return Some(why);
    }
    if Path::new(work).exists() && un::is_reparse(work) {
        return Some("It is a link to another folder".into());
    }
    None
}

/// `--uninstall-selftest <report> <work folder>`: returns the number of failed checks.
pub fn run(report: &str, work: &str) -> i32 {
    let mut log = Log {
        text: String::new(),
        bad: 0,
    };
    // Path.GetFullPath(work): a relative folder is taken from the current directory
    let work = if Path::new(work).is_absolute() {
        full(work)
    } else {
        std::env::current_dir()
            .ok()
            .and_then(|c| full(&combine(&c.to_string_lossy(), work)))
    };
    let prot = un::protected_dirs();
    let work = match work {
        Some(w) => match work_folder_problem(&w, &prot) {
            None => Some(w),
            Some(why) => {
                log.check(false, &format!("won't use {w} as the work folder ({why})"));
                None
            }
        },
        None => {
            log.check(false, "the work folder path isn't valid");
            None
        }
    };
    if let Some(work) = &work {
        if let Err(e) = body(&mut log, work, &prot) {
            log.check(false, &format!("crashed: {e}"));
        }
    }
    let head = if log.bad == 0 {
        "ALL PASSED".to_string()
    } else {
        format!("{} FAILED", log.bad)
    };
    let text = format!("{head}\r\n{}", log.text);
    let _ = fs::write(report, text.as_bytes());
    if let Some(work) = &work {
        wipe(work);
    }
    log.bad
}

fn body(log: &mut Log, work: &str, prot: &[String]) -> io::Result<()> {
    wipe(work);
    let games = combine(work, "Games");
    let fake = combine(&games, "Fake Game");
    let other = combine(&games, "Other Game");
    let outside = combine(work, "Outside");
    let roaming = combine(work, "AppData\\Roaming");
    let local = combine(work, "AppData\\Local");
    let docs = combine(work, "Docs");

    file(&combine(&fake, "FakeGame.exe"), 64)?;
    file(&combine(&fake, "data\\pak0.bin"), 2048)?;
    file(&combine(&fake, "data\\deep\\a\\b\\c\\pak1.bin"), 512)?;
    let ro = file(&combine(&fake, "data\\readonly.cfg"), 1)?;
    win::set_attrs(&ro, 0x1 | 0x2); // ReadOnly | Hidden
    file(&combine(&other, "Other.exe"), 64)?;
    let keep_outside = file(&combine(&outside, "must-survive.txt"), 1)?;
    let save1 = file(&combine(&roaming, "Fake Game\\save.dat"), 16)?;
    let save2 = file(&combine(&docs, "Fake Studio\\FakeGame\\config.ini"), 1)?;
    let keep_other = file(&combine(&local, "Other Game\\keep.dat"), 1)?;
    let keep_similar = file(&combine(&local, "Fake Game Tools\\keep.dat"), 1)?;
    // a link inside the game folder pointing outside it: the link goes, the target must stay
    let linked = combine(&fake, "linked");
    if let Ok(mut mk) = win::run_hidden(
        "cmd.exe",
        &format!("/c mklink /J \"{linked}\" \"{outside}\""),
    ) {
        let _ = mk.wait();
    }
    log.check(Path::new(&linked).is_dir(), "test setup: junction created");

    let mut lib = LibraryData {
        scan_folders: vec![games.clone()],
        ..Default::default()
    };
    let g = GameEntry {
        id: Some("folder:fake".into()),
        name: Some("Fake Game".into()),
        source: Some("PC".into()),
        install_dir: Some(fake.clone()),
        launch_target: Some(combine(&fake, "FakeGame.exe")),
        ..Default::default()
    };
    let o = GameEntry {
        id: Some("folder:other".into()),
        name: Some("Other Game".into()),
        source: Some("PC".into()),
        install_dir: Some(other.clone()),
        launch_target: Some(combine(&other, "Other.exe")),
        ..Default::default()
    };
    lib.games.push(g.clone());
    lib.games.push(o);

    // ---- safety: things that must never be deleted
    let f = |x: SpecialFolder| un::folder(x).unwrap_or_default();
    let never = vec![
        "C:\\".to_string(),
        f(SpecialFolder::Windows),
        f(SpecialFolder::UserProfile),
        f(SpecialFolder::MyDocuments),
        f(SpecialFolder::ProgramFiles),
        f(SpecialFolder::ApplicationData),
        f(SpecialFolder::LocalApplicationData),
        store::dir().to_string_lossy().into_owned(),
        "D:\\".into(),
        "D:\\Games".into(),
        "C:\\Program Files (x86)\\Steam\\steamapps\\common".into(),
        "C:\\Program Files (x86)\\Steam".into(),
        dir_name(&gs_core::exe_path()).unwrap_or_default(),
        games.clone(),
        other.clone(),
        work.to_string(),
        combine(work, "AppData"),
    ];
    for n in &never {
        let why = un::safety_problem(n, &lib, Some(&g), prot);
        let extra = why
            .as_ref()
            .map(|w| format!("   ({w})"))
            .unwrap_or_default();
        log.check(why.is_some(), &format!("refuses to delete {n}{extra}"));
    }
    log.check(
        un::safety_problem(&fake, &lib, Some(&g), prot).is_none(),
        "allows deleting the game's own folder",
    );

    // ---- finding the game folder for a game added by its .exe
    let manual = GameEntry {
        name: Some("Manual".into()),
        source: Some("Manual".into()),
        launch_target: Some(combine(&games, "Manual Game\\bin\\x64\\m.exe")),
        install_dir: Some(combine(&games, "Manual Game\\bin\\x64")),
        ..Default::default()
    };
    let mr = un::game_root(&manual);
    log.check(
        mr.as_deref()
            .is_some_and(|r| crate::paths::eq_ci(r, &combine(&games, "Manual Game"))),
        &format!(
            "game added by .exe in bin\\x64 -> whole game folder ({})",
            mr.as_deref().unwrap_or("")
        ),
    );

    // ---- leftovers: exactly the two that belong to Fake Game
    let left = un::find_leftovers(
        &g,
        Some(&fake),
        &lib,
        &[roaming.clone(), local.clone(), docs.clone()],
        prot,
    );
    for l in &left {
        log.line(&format!("      leftover found: {l}"));
    }
    log.check(
        left.len() == 2
            && left.iter().any(|x| x.ends_with("Roaming\\Fake Game"))
            && left.iter().any(|x| x.ends_with("Fake Studio\\FakeGame")),
        "finds the game's saves/settings and nothing else",
    );

    // ---- blocked while the game is running
    let ping_copy = combine(&fake, "FakeRunning.exe");
    fs::copy(combine(&win::system_dir(), "ping.exe"), &ping_copy)?;
    let running = win::run_hidden(&ping_copy, "-n 30 127.0.0.1");
    std::thread::sleep(Duration::from_millis(500));
    let blocked = un::plan(&g, &lib);
    log.check(
        blocked
            .blocker
            .as_deref()
            .is_some_and(|b| b.starts_with("Close")),
        &format!(
            "won't uninstall while the game is running ({})",
            blocked.blocker.as_deref().unwrap_or("")
        ),
    );
    if let Ok(mut r) = running {
        let _ = r.kill();
        let _ = r.wait();
    }
    std::thread::sleep(Duration::from_millis(300));

    // ---- the real plan for the fake game (reads the real PC for shortcuts/leftovers, deletes nothing yet)
    let mut plan = un::plan(&g, &lib);
    let ready = match &plan.blocker {
        Some(b) => b.clone(),
        None => format!(
            "{}, {} in {} files",
            s(&plan.method),
            size(plan.game_bytes),
            plan.game_files
        ),
    };
    log.check(plan.blocker.is_none(), &format!("plan ready: {ready}"));
    log.check(
        plan.method.as_deref() == Some("delete"),
        "no store or uninstaller -> files are deleted directly",
    );
    // use the test leftovers, not anything real
    plan.leftovers = left.clone();
    plan.leftover_bytes = left.iter().map(|x| un::size_of(x)).sum();
    plan.shortcuts.clear();
    plan.registry_keys.clear();
    let expected = plan.total_bytes(true);

    let mut stages: Vec<String> = Vec::new();
    let mut last_done = -1i64;
    let mut monotonic = true;
    let res = un::run(
        &plan,
        true,
        &lib,
        |pr| {
            if !stages.contains(&pr.stage) {
                stages.push(pr.stage.clone());
            }
            if pr.done < last_done {
                monotonic = false;
            }
            last_done = pr.done;
        },
        || false,
        false,
    );
    log.line(&format!("      stages: {}", stages.join(" > ")));
    log.check(
        !Path::new(&fake).is_dir(),
        "game folder deleted (including a read-only hidden file and deep folders)",
    );
    log.check(
        !Path::new(&save1).is_file() && !Path::new(&save2).is_file(),
        "saves/settings deleted",
    );
    log.check(
        !Path::new(&combine(&roaming, "Fake Game")).is_dir()
            && !Path::new(&combine(&docs, "Fake Studio\\FakeGame")).is_dir(),
        "their folders removed too",
    );
    log.check(
        Path::new(&keep_outside).is_file(),
        "the folder a link pointed to is untouched",
    );
    log.check(
        Path::new(&keep_other).is_file() && Path::new(&other).is_dir(),
        "the other game and its files are untouched",
    );
    log.check(
        Path::new(&keep_similar).is_file(),
        "a similarly named folder (Fake Game Tools) is untouched",
    );
    log.check(
        Path::new(&combine(&docs, "Fake Studio")).is_dir(),
        "the publisher folder above the save folder is kept",
    );
    log.check(
        res.failed == 0 && res.game_gone,
        "result: nothing failed, game gone",
    );
    log.check(
        res.freed == expected,
        &format!("freed {} = expected {}", size(res.freed), size(expected)),
    );
    log.check(monotonic, "progress only goes forward");

    // ---- in-use file: reported, not hidden
    let fake2 = combine(&games, "Fake Game 2");
    file(&combine(&fake2, "Game2.exe"), 8)?;
    let locked = file(&combine(&fake2, "locked.bin"), 8)?;
    let g2 = GameEntry {
        id: Some("folder:fake2".into()),
        name: Some("Fake Game 2".into()),
        source: Some("PC".into()),
        install_dir: Some(fake2.clone()),
        launch_target: Some(combine(&fake2, "Game2.exe")),
        ..Default::default()
    };
    lib.games.push(g2.clone());
    {
        use std::os::windows::fs::OpenOptionsExt;
        let _hold = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&locked)?;
        let mut p2 = un::plan(&g2, &lib);
        p2.leftovers.clear();
        p2.leftover_bytes = 0;
        p2.shortcuts.clear();
        p2.registry_keys.clear();
        let r2 = un::run(&p2, false, &lib, |_| {}, || false, false);
        log.check(
            r2.failed == 1 && Path::new(&locked).is_file(),
            &format!(
                "a file in use is counted as not removed (failed={})",
                r2.failed
            ),
        );
    }

    // ---- saves are backed up before they're deleted, and can be put back exactly
    let fake3 = combine(&games, "Fake Game 3");
    file(&combine(&fake3, "Game3.exe"), 8)?;
    let save_dir3 = combine(&roaming, "Fake Game 3");
    let s3a = file(&combine(&save_dir3, "slot1.sav"), 33)?;
    let s3b = file(&combine(&save_dir3, "profiles\\deep\\settings.ini"), 5)?;
    let before3 = fs::read(&s3b)?;
    let g3 = GameEntry {
        id: Some("folder:fake3".into()),
        name: Some("Fake Game 3".into()),
        source: Some("PC".into()),
        install_dir: Some(fake3.clone()),
        launch_target: Some(combine(&fake3, "Game3.exe")),
        ..Default::default()
    };
    lib.games.push(g3.clone());
    let mut p3 = un::plan(&g3, &lib);
    p3.leftovers = vec![save_dir3.clone()];
    p3.leftover_bytes = un::size_of(&save_dir3);
    p3.shortcuts.clear();
    p3.registry_keys.clear();
    let r3 = un::run(&p3, true, &lib, |_| {}, || false, true);
    log.check(
        r3.backup_path
            .as_deref()
            .is_some_and(|b| Path::new(b).is_file())
            && !r3.backup_failed,
        &format!(
            "saves zipped before uninstalling: {}",
            r3.backup_path.as_deref().unwrap_or("")
        ),
    );
    log.check(
        !Path::new(&fake3).is_dir() && !Path::new(&save_dir3).is_dir(),
        "game and save folder removed after the backup",
    );
    let b3 = save_backups::for_game(&g3);
    log.check(
        b3.as_ref().is_some_and(|b| b.folders.len() == 1),
        "the backup is found again for the same game",
    );
    if let Some(b3) = &b3 {
        let n3 = save_backups::restore(b3).unwrap_or(-1);
        let same_bytes = fs::read(&s3b).map(|b| b == before3).unwrap_or(false);
        log.check(
            n3 == 2 && Path::new(&s3a).is_file() && same_bytes,
            &format!("restore puts both files back, byte for byte ({n3} files)"),
        );
        save_backups::delete(b3);
        log.check(!Path::new(&b3.zip_path).is_file(), "backup can be deleted");
    }
    for extra in save_backups::all()
        .iter()
        .filter(|x| x.game_id.as_deref() == Some("folder:fake3"))
    {
        save_backups::delete(extra);
    }
    Ok(())
}

#[cfg(test)]
mod t {
    use super::*;

    #[test]
    fn work_folder_guard() {
        // checked only: nothing is run on these folders
        let prot = un::protected_dirs();
        for f in [
            Some("C:\\".to_string()),
            un::folder(SpecialFolder::UserProfile),
            un::folder(SpecialFolder::MyDocuments),
            un::folder(SpecialFolder::Windows),
        ]
        .into_iter()
        .flatten()
        {
            assert!(work_folder_problem(&f, &prot).is_some(), "{f}");
        }
        assert!(work_folder_problem("D:\\Games", &prot).is_some());
        assert!(
            work_folder_problem(&format!("{}gs-selftest-work", win::temp_path()), &prot).is_none()
        );
    }
}
