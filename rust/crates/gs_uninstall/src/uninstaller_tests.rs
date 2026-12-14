use super::*;

fn game(id: &str, name: &str, dir: &str, exe: &str) -> GameEntry {
    GameEntry {
        id: Some(id.into()),
        name: Some(name.into()),
        source: Some("PC".into()),
        install_dir: if dir.is_empty() {
            None
        } else {
            Some(dir.into())
        },
        launch_target: if exe.is_empty() {
            None
        } else {
            Some(exe.into())
        },
        ..Default::default()
    }
}

fn prot() -> Vec<String> {
    [
        "C:",
        "D:",
        "C:\\Windows",
        "C:\\Program Files",
        "C:\\Users",
        "C:\\Users\\me",
        "C:\\Users\\me\\AppData\\Roaming",
        "D:\\Games",
        "D:\\SteamLibrary",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect()
}

fn lib() -> LibraryData {
    let mut l = LibraryData {
        scan_folders: vec!["E:\\MyGames".into(), "E:\\MyGames\\Single Game".into()],
        ..Default::default()
    };
    l.games.push(game(
        "a",
        "Alpha",
        "D:\\Games\\Alpha",
        "D:\\Games\\Alpha\\alpha.exe",
    ));
    l.games.push(game(
        "b",
        "Beta",
        "D:\\Other\\Beta",
        "D:\\Other\\Beta\\beta.exe",
    ));
    l.games
        .push(game("c", "Gamma", "", "F:\\Stuff\\Gamma\\gamma.exe"));
    l.games.push(game("d", "Delta", "", "steam://rungameid/1"));
    l
}

#[test]
fn safety_rules() {
    let lib = lib();
    let p = prot();
    let me = lib.games[0].clone();
    let why = |d: &str| safety_problem(d, &lib, Some(&me), &p);
    // whole drives
    assert_eq!(why("C:\\").as_deref(), Some("That's a whole drive"));
    assert_eq!(
        why("C:").as_deref(),
        Some("That's a whole drive"),
        "never the current directory"
    );
    assert_eq!(why("Z:\\").as_deref(), Some("That's a whole drive"));
    assert_eq!(why("Z:\\..").as_deref(), Some("That's a whole drive"));
    assert_eq!(
        why("\\\\server\\share").as_deref(),
        Some("That's a whole drive")
    );
    assert_eq!(
        why("\\\\server\\share\\games\\x").as_deref(),
        Some("Network folders aren't deleted")
    );
    // paths that aren't valid / not absolute
    for bad in [
        "",
        "   ",
        "relative\\x",
        "C:relative",
        "\\rooted",
        "C:\\a*b",
        "C:\\a\\b:c",
        "D:\\x\"y",
    ] {
        assert_eq!(
            why(bad).as_deref(),
            Some("The folder path isn't valid"),
            "{bad}"
        );
    }
    // protected folders and anything above them
    assert_eq!(
        why("C:\\Windows").as_deref(),
        Some("That's a system or shared folder (C:\\Windows)")
    );
    assert_eq!(
        why("c:\\program files\\").as_deref(),
        Some("That's a system or shared folder (c:\\program files)")
    );
    assert_eq!(
        why("C:\\Users\\me\\AppData").as_deref(),
        Some("That folder contains C:\\Users\\me\\AppData\\Roaming")
    );
    // inside Windows (new in version 3)
    assert_eq!(
        why("C:\\Windows\\SysWOW64").as_deref(),
        Some("That's a system or shared folder (C:\\Windows\\SysWOW64)")
    );
    assert!(why("C:\\Windows\\System32\\drivers").is_some());
    // store / library / user folder names anywhere
    for n in [
        "X:\\steamapps",
        "X:\\Lib\\common",
        "X:\\a\\Steam",
        "X:\\Epic Games",
        "X:\\b\\Program Files (x86)",
        "X:\\c\\Documents",
        "X:\\d\\Saved Games",
        "X:\\e\\system32",
        "X:\\f\\ONEDRIVE",
        "X:\\g\\Riot Client",
    ] {
        let w = why(n).unwrap_or_default();
        assert!(
            w.starts_with("That's a store or library folder"),
            "{n}: {w}"
        );
    }
    assert!(why("X:\\Steam Games").is_none(), "only whole names count");
    // other games
    assert_eq!(
        why("D:\\Other\\Beta").as_deref(),
        Some("It shares files with Beta")
    );
    assert_eq!(
        why("D:\\Other\\Beta\\sub").as_deref(),
        Some("It shares files with Beta")
    );
    assert_eq!(
        why("D:\\Other").as_deref(),
        Some("It shares files with Beta")
    );
    assert_eq!(
        why("F:\\Stuff\\Gamma").as_deref(),
        Some("It contains Gamma")
    );
    assert_eq!(why("F:\\Stuff").as_deref(), Some("It contains Gamma"));
    assert!(
        why("F:\\Stuff\\Gamma2").is_none(),
        "a longer name isn't the same folder"
    );
    // scan folders: never a folder above one; the scan folder itself may go (a game added as a folder)
    assert_eq!(
        why("E:\\MyGames").as_deref(),
        Some("It contains your game folder E:\\MyGames\\Single Game")
    );
    assert!(why("E:\\MyGames\\Single Game").is_none());
    assert!(why("E:\\MyGames\\Some Game").is_none());
    // the game's own folder is fine; for anyone else it isn't
    assert!(why("D:\\Games\\Alpha").is_none());
    assert!(why("D:\\Games\\Alpha\\").is_none());
    assert_eq!(
        safety_problem("D:\\Games\\Alpha", &lib, None, &p).as_deref(),
        Some("It shares files with Alpha")
    );
    assert_eq!(
        safety_problem("D:\\Games\\Alpha", &lib, Some(&lib.games[1]), &p).as_deref(),
        Some("It shares files with Alpha")
    );
    // same game by id (a clone, as the UI keeps in the plan)
    let clone = lib.games[0].clone();
    assert!(safety_problem("D:\\Games\\Alpha", &lib, Some(&clone), &p).is_none());
    // a game without an id is never "self" for another entry without one
    let mut l2 = lib.clone();
    l2.games[0].id = None;
    let mut anon = l2.games[0].clone();
    anon.name = Some("Anon".into());
    assert!(safety_problem("D:\\Games\\Alpha", &l2, Some(&anon), &p).is_some());
    assert!(
        safety_problem("D:\\Games\\Alpha", &l2, Some(&l2.games[0]), &p).is_none(),
        "the very same entry is"
    );
}

#[test]
fn real_protected_folders() {
    let p = protected_dirs();
    let lib = LibraryData::default();
    let f = |x: Folder| win::folder(x).unwrap_or_default();
    let must = [
        "C:\\".to_string(),
        f(Folder::Windows),
        f(Folder::System),
        f(Folder::UserProfile),
        f(Folder::MyDocuments),
        f(Folder::ProgramFiles),
        f(Folder::ProgramFilesX86),
        f(Folder::ApplicationData),
        f(Folder::LocalApplicationData),
        f(Folder::Desktop),
        f(Folder::Programs),
        f(Folder::CommonApplicationData),
        win::temp_path(),
        store::dir().to_string_lossy().into_owned(),
        "C:\\Program Files (x86)\\Steam".into(),
        "C:\\Program Files (x86)\\Steam\\steamapps\\common".into(),
        "C:\\Users".into(),
        dir_name(&gs_core::exe_path()).unwrap_or_default(),
    ];
    for m in must {
        assert!(
            safety_problem(&m, &lib, None, &p).is_some(),
            "{m} must be refused"
        );
    }
    assert!(
        p.iter().any(|x| x == "C:"),
        "drive roots are protected: {p:?}"
    );
    let temp_child = format!("{}gs-some-game", win::temp_path());
    assert!(
        safety_problem(&temp_child, &lib, None, &p).is_none(),
        "a folder inside temp is fine"
    );
}

#[test]
fn norm_like_dotnet() {
    assert_eq!(norm("Marvel's Spider-Man 2"), "marvelsspiderman2");
    assert_eq!(norm("Pokémon™ Legends"), "pokémonlegends");
    assert_eq!(
        norm("Half-Life²"),
        "halflife",
        "superscripts aren't digits to .NET"
    );
    assert_eq!(
        norm("Final Fantasy Ⅻ"),
        "finalfantasy",
        "roman numerals aren't letters to .NET"
    );
    assert_eq!(
        norm("İstanbul"),
        "İstanbul",
        ".NET has no one-to-many lower-casing"
    );
    assert_eq!(norm("ÆON  Ω-7"), "æonω7");
    assert_eq!(norm("😀Game"), "game");
    assert_eq!(norm(""), "");
}

#[test]
fn leftover_name_rules() {
    let g = game(
        "x",
        "Fake Game™: Deluxe Edition",
        "",
        "D:\\G\\FakeGame-Win64.exe",
    );
    let n = leftover_names(&g, Some("D:\\G\\Fake Game Folder"));
    assert!(n.contains("fakegamedeluxeedition"));
    assert!(n.contains("fakegame"), "edition suffix dropped");
    assert!(n.contains("fakegamefolder"), "folder name");
    assert!(n.contains("fakegamewin64"), "exe name");
    let g = game("x", "Launcher", "", "D:\\G\\game.exe");
    assert!(
        leftover_names(&g, Some("D:\\G\\Bin")).is_empty(),
        "generic names never match"
    );
    let g = game("x", "Ori", "", "D:\\G\\abcd.exe");
    assert!(
        leftover_names(&g, None).is_empty(),
        "names under 4 letters and exe names under 5 are skipped"
    );
    let g = game("x", "Hades II - Complete", "", "");
    let n = leftover_names(&g, None);
    assert!(n.contains("hadesii") && n.contains("hadesiicomplete"));
    let g = game("x", "Doom — Anniversary", "", "");
    assert!(leftover_names(&g, None).contains("doom"));
    let g = game("x", "Directive 8020 - Prologue", "", "");
    assert!(
        !leftover_names(&g, None).contains("directive8020"),
        "only edition words are dropped"
    );
}

fn temp(name: &str) -> String {
    let d = format!(
        "{}gs_uninstall_test_{}_{}",
        win::temp_path(),
        name,
        std::process::id()
    );
    wipe(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn wipe(d: &str) {
    if Path::new(d).exists() {
        let (mut a, mut b, mut c) = (0, 0, Vec::new());
        delete_tree(d, &mut a, &mut b, &mut c, &mut |_| {});
    }
}

fn mk(p: &str, bytes: usize) {
    fs::create_dir_all(dir_name(p).unwrap()).unwrap();
    fs::write(p, vec![1u8; bytes]).unwrap();
}

fn junction(link: &str, target: &str) -> bool {
    if let Ok(mut c) = win::run_hidden("cmd.exe", &format!("/c mklink /J \"{link}\" \"{target}\""))
    {
        let _ = c.wait();
    }
    is_reparse(link)
}

#[test]
fn game_roots() {
    let t = temp("roots");
    let mut g = game(
        "m",
        "M",
        &format!("{t}\\Manual Game\\Bin\\x64"),
        &format!("{t}\\Manual Game\\Bin\\x64\\m.exe"),
    );
    g.source = Some("Manual".into());
    assert_eq!(
        game_root(&g).as_deref(),
        Some(format!("{t}\\Manual Game").as_str())
    );
    // not a game added by .exe: no climbing
    g.source = Some("PC".into());
    assert_eq!(
        game_root(&g).as_deref(),
        Some(format!("{t}\\Manual Game\\Bin\\x64").as_str())
    );
    // no InstallDir: the exe's folder
    let g = game("m", "M", "", "D:\\X\\Y\\y.exe");
    assert_eq!(game_root(&g).as_deref(), Some("D:\\X\\Y"));
    assert_eq!(game_root(&game("m", "M", "", "steam://run/1")), None);
    assert_eq!(game_root(&game("m", "M", "", "")), None);
    // Unreal: <Game>\<Project>\Binaries\Win64 -> <Game>
    fs::create_dir_all(format!("{t}\\Unreal Game\\Engine")).unwrap();
    fs::create_dir_all(format!("{t}\\Unreal Game\\Proj\\Content")).unwrap();
    fs::create_dir_all(format!("{t}\\Unreal Game\\Proj\\Binaries\\Win64")).unwrap();
    let mut u = game(
        "u",
        "U",
        &format!("{t}\\Unreal Game\\Proj\\Binaries\\Win64"),
        "",
    );
    u.source = Some("Manual".into());
    assert_eq!(
        game_root(&u).as_deref(),
        Some(format!("{t}\\Unreal Game").as_str())
    );
    // climbing can reach a drive root, which safety_problem then refuses
    let mut r = game("r", "R", "C:\\game\\bin", "");
    r.source = Some("Manual".into());
    let root = game_root(&r).unwrap();
    assert_eq!(root, "C:\\");
    assert_eq!(
        safety_problem(&root, &LibraryData::default(), None, &prot()).as_deref(),
        Some("That's a whole drive")
    );
    wipe(&t);
}

#[test]
fn command_lines() {
    assert!(path_in("\"D:\\Games\\X\\unins000.exe\" /S", "D:\\Games\\X"));
    assert!(path_in("D:\\Games\\X\\uninstall.exe /S", "d:\\games\\x"));
    assert!(path_in("D:\\Games\\X\\game.exe,0", "D:\\Games\\X"));
    assert!(!path_in("MsiExec.exe /X{123}", "D:\\Games\\X"));
    assert!(!path_in("D:\\Games\\X2\\a.exe", "D:\\Games\\X"));
    assert_eq!(
        split_command(" \"C:\\a b\\unins000.exe\"  /x "),
        ("C:\\a b\\unins000.exe".into(), "/x".into())
    );
    assert_eq!(
        split_command("C:\\a b\\un.exe /S /D"),
        ("C:\\a b\\un.exe".into(), "/S /D".into())
    );
    assert_eq!(
        split_command("MsiExec.exe /I{ABC}"),
        ("MsiExec.exe".into(), "/I{ABC}".into())
    );
    assert_eq!(
        split_command("rundll32 foo"),
        ("rundll32 foo".into(), "".into())
    );
    assert!(entry_matches(
        Some("\"D:\\Games\\X\\\""),
        None,
        None,
        "D:\\Games\\X"
    ));
    assert!(entry_matches(
        None,
        Some("\"D:\\Games\\X\\unins000.exe\""),
        None,
        "D:\\Games\\X"
    ));
    assert!(entry_matches(
        None,
        None,
        Some("D:\\Games\\X\\x.exe,0"),
        "D:\\Games\\X"
    ));
    assert!(
        !entry_matches(
            Some("D:\\Elsewhere"),
            None,
            Some("D:\\Games\\X\\x.exe,0"),
            "D:\\Games\\X"
        ),
        "the icon only counts without a location"
    );
    assert!(
        !entry_matches(Some("D:\\Games"), None, None, "D:\\Games\\X"),
        "a parent location isn't the game"
    );
}

#[test]
fn file_urls() {
    assert_eq!(
        file_uri_path("file:///C:/Games/My%20Game/x.exe").as_deref(),
        Some("C:\\Games\\My Game\\x.exe")
    );
    assert_eq!(
        file_uri_path("file://server/share/x.exe").as_deref(),
        Some("\\\\server\\share\\x.exe")
    );
    assert_eq!(
        file_uri_path("FILE:///D:/%C3%A9.exe").as_deref(),
        Some("D:\\é.exe")
    );
    assert_eq!(
        file_uri_path("file:///C:/100%").as_deref(),
        Some("C:\\100%")
    );
}

#[test]
fn deletes_a_tree_without_following_links() {
    let t = temp("tree");
    let g = format!("{t}\\Game");
    let outside = format!("{t}\\Outside");
    mk(&format!("{g}\\game.exe"), 5000);
    mk(&format!("{g}\\a\\b\\c\\deep.bin"), 7000);
    mk(&format!("{g}\\ro.cfg"), 10);
    win::set_attrs(&format!("{g}\\ro.cfg"), 0x1 | 0x2 | 0x4);
    win::set_attrs(&format!("{g}\\a\\b"), 0x1);
    mk(&format!("{outside}\\keep.txt"), 3);
    assert!(
        junction(&format!("{g}\\link"), &outside),
        "test setup: junction"
    );
    assert!(has_exe(&g));
    assert_eq!(size_of(&g), 12010, "the link isn't counted");
    let (mut freed, mut failed, mut admin) = (0i64, 0i32, Vec::new());
    let mut seen = Vec::new();
    delete_tree(&g, &mut freed, &mut failed, &mut admin, &mut |b| {
        seen.push(b)
    });
    assert!(!Path::new(&g).exists(), "everything went");
    assert!(
        Path::new(&format!("{outside}\\keep.txt")).is_file(),
        "the link's target is untouched"
    );
    assert_eq!((freed, failed), (12010, 0));
    assert!(admin.is_empty());
    assert!(seen.windows(2).all(|w| w[0] <= w[1]) && seen.last() == Some(&12010));
    assert!(!has_exe(&g));
    wipe(&t);
}

#[test]
fn leftovers_in_a_fake_profile() {
    let t = temp("left");
    let roaming = format!("{t}\\Roaming");
    let local = format!("{t}\\Local");
    let docs = format!("{t}\\Docs");
    let elsewhere = format!("{t}\\Elsewhere");
    mk(&format!("{roaming}\\Fake Game\\save.dat"), 10);
    mk(&format!("{roaming}\\Fake Game\\sub\\x.dat"), 10);
    mk(&format!("{docs}\\Studio\\FakeGame\\cfg.ini"), 10);
    mk(&format!("{docs}\\Studio\\FAKE-GAME\\cfg.ini"), 10);
    mk(&format!("{local}\\Other Game\\keep.dat"), 10);
    mk(&format!("{local}\\Fake Game Tools\\keep.dat"), 10);
    mk(&format!("{elsewhere}\\keep.dat"), 10);
    let link_ok = junction(&format!("{local}\\FakeGame"), &elsewhere);
    let mut lib = LibraryData::default();
    let g = game(
        "f",
        "Fake Game",
        &format!("{t}\\Games\\Fake Game"),
        &format!("{t}\\Games\\Fake Game\\FakeGame.exe"),
    );
    lib.games.push(g.clone());
    lib.games
        .push(game("o", "Other Game", &format!("{t}\\Games\\Other"), ""));
    let mut left = find_leftovers(
        &g,
        Some(&format!("{t}\\Games\\Fake Game")),
        &lib,
        &[roaming.clone(), local.clone(), docs.clone()],
        &prot(),
    );
    left.sort();
    let mut want = vec![
        format!("{roaming}\\Fake Game"),
        format!("{docs}\\Studio\\FakeGame"),
        format!("{docs}\\Studio\\FAKE-GAME"),
    ];
    want.sort();
    assert_eq!(
        left, want,
        "the similar name, the other game and the link are skipped"
    );
    assert!(link_ok, "test setup: junction");
    // a name that also belongs to another game is never matched
    lib.games.push(game("dup", "FakeGame", "", ""));
    let left = find_leftovers(&g, None, &lib, &[roaming.clone(), docs.clone()], &prot());
    assert!(left.is_empty(), "{left:?}");
    wipe(&t);
}

#[test]
fn elevated_mode_checks_everything_itself() {
    // only list files GameShelf wrote in temp are accepted
    assert_eq!(
        elevated_delete("C:\\Somewhere\\GameShelf-uninstall-x.txt"),
        2
    );
    assert_eq!(
        elevated_delete(&format!("{}other-list.txt", win::temp_path())),
        2
    );
    assert_eq!(
        elevated_delete(&format!(
            "{}..\\GameShelf-uninstall-x.txt",
            win::temp_path()
        )),
        2
    );

    let t = temp("elev");
    let game_dir = format!("{t}\\Some Game");
    let outside = format!("{t}\\Outside");
    mk(&format!("{game_dir}\\a\\x.bin"), 1000);
    mk(&format!("{outside}\\keep.txt"), 5);
    mk(&format!("{t}\\not-a-shortcut.txt"), 5);
    let link = format!("{t}\\Linked Game");
    assert!(junction(&link, &outside));
    let list = format!(
        "{}GameShelf-uninstall-test{}.txt",
        win::temp_path(),
        std::process::id()
    );
    let windows = win::folder(Folder::Windows).unwrap_or_else(|| "C:\\Windows".into());
    let lines = [
        format!("dir|{game_dir}"),
        format!("dir|{windows}"),
        "dir|C:\\".to_string(),
        format!("dir|{link}"),
        format!("file|{t}\\not-a-shortcut.txt"),
        "reg|HKCU|64|SOFTWARE\\Somewhere\\Else".to_string(),
        "nonsense".to_string(),
    ];
    fs::write(&list, format!("\u{FEFF}{}\r\n", lines.join("\r\n"))).unwrap();
    assert_eq!(elevated_delete(&list), 0);
    let result = fs::read_to_string(format!("{list}.result")).unwrap_or_default();
    let _ = fs::remove_file(&list);
    let _ = fs::remove_file(format!("{list}.result"));
    assert!(!Path::new(&game_dir).exists(), "the game folder went");
    assert!(Path::new(&windows).is_dir());
    assert!(
        Path::new(&format!("{outside}\\keep.txt")).is_file(),
        "never through a link"
    );
    assert!(
        Path::new(&format!("{t}\\not-a-shortcut.txt")).is_file(),
        "only shortcuts and Epic manifests"
    );
    assert_eq!(
        result, "1000|4",
        "freed|failed: Windows, C:\\, the link and the text file were refused"
    );
    wipe(&t);
}

#[test]
fn run_reports_a_store_that_cant_start() {
    let t = temp("run");
    let g = game("r", "Riot Thing", "", "");
    let p = UninstallPlan {
        game: g,
        method: Some("riot".into()),
        run_exe: Some(format!("{t}\\missing\\RiotClientServices.exe")),
        run_args: Some("--uninstall-product=x".into()),
        ..Default::default()
    };
    let mut stages = Vec::new();
    let r = run(
        &p,
        false,
        &LibraryData::default(),
        |pr| stages.push(pr.stage.clone()),
        || false,
        false,
    );
    assert!(!r.cancelled);
    assert!(
        r.error.as_deref().is_some_and(|e| !e.is_empty()),
        "{:?}",
        r.error
    );
    assert_eq!(stages, vec!["confirm-riot".to_string()]);
    // the game's own uninstaller failing to start is not an error; stopping the wait is a cancel
    let p = UninstallPlan {
        method: Some("uninstaller".into()),
        ..p
    };
    let r = run(&p, false, &LibraryData::default(), |_| {}, || true, false);
    assert!(r.cancelled && r.error.is_none());
    wipe(&t);
}

#[test]
fn full_selftest_in_a_temp_folder() {
    // the --uninstall-selftest mode: a fake game, fake saves, a junction, a running copy of ping.exe,
    // a locked file and a save backup round trip, all inside this folder
    let t = temp("selftest");
    let work = format!("{t}\\work");
    let report = format!("{t}\\report.txt");
    let bad = crate::selftest::run(&report, &work);
    let text = fs::read_to_string(&report).unwrap_or_default();
    assert_eq!(bad, 0, "{text}");
    assert!(text.starts_with("ALL PASSED\r\n"), "{text}");
    assert!(!Path::new(&work).exists(), "the work folder is cleaned up");
    wipe(&t);
}

#[test]
fn a_link_given_as_the_root_only_loses_the_link() {
    let t = temp("rootlink");
    let target = format!("{t}\\Target");
    mk(&format!("{target}\\keep.txt"), 9);
    let link = format!("{t}\\Link");
    assert!(junction(&link, &target), "test setup: junction");
    let (mut freed, mut failed, mut admin) = (0i64, 0i32, Vec::new());
    delete_tree(&link, &mut freed, &mut failed, &mut admin, &mut |_| {});
    assert!(!Path::new(&link).exists());
    assert!(Path::new(&format!("{target}\\keep.txt")).is_file());
    assert_eq!((freed, failed), (0, 0));
    wipe(&t);
}
