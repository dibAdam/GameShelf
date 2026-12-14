//! Installing and removing, in a throwaway folder. It writes the per-user "Installed apps" and start-with-Windows
//! registry entries, so it only runs when GAMESHELF_TEST_INSTALL=1 is set (on a test PC or in a sandbox).

const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\GameShelf";

#[test]
fn installs_and_removes() {
    if std::env::var_os("GAMESHELF_TEST_INSTALL").is_none() {
        eprintln!("skipped: set GAMESHELF_TEST_INSTALL=1 to run (it changes this user's registry)");
        return;
    }
    let root = std::env::temp_dir().join(format!("gs_install_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (lad, sc) = (root.join("lad"), root.join("shortcuts"));
    std::fs::create_dir_all(&lad).unwrap();
    std::fs::create_dir_all(&sc).unwrap();
    std::env::set_var("LOCALAPPDATA", &lad);
    std::env::set_var("GAMESHELF_SHORTCUT_DIR", &sc);
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);

    assert_eq!(gs_update::install_dir(), lad.join(r"Programs\GameShelf"));
    gs_update::install_self().unwrap();
    let exe = gs_update::installed_exe();
    assert_eq!(std::fs::read(&exe).unwrap(), std::fs::read(std::env::current_exe().unwrap()).unwrap());
    assert_eq!(gs_update::installed_version(), Some(gs_update::Version::current()));
    assert!(sc.join("GameShelf.lnk").is_file());
    let key = hkcu.open_subkey(UNINSTALL_KEY).unwrap();
    let un: String = key.get_value("UninstallString").unwrap();
    assert_eq!(un, format!("\"{}\" --remove-gameshelf", exe.display()));
    let dv: String = key.get_value("DisplayVersion").unwrap();
    assert_eq!(dv, gs_update::Version::current().to_string());
    drop(key);
    // again: nothing breaks, still one program file
    gs_update::install_self().unwrap();
    let files: Vec<_> = std::fs::read_dir(gs_update::install_dir()).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(files.len(), 2, "{files:?}"); // GameShelf.exe and version.txt

    gs_update::remove_files();
    assert!(!sc.join("GameShelf.lnk").exists());
    assert!(hkcu.open_subkey(UNINSTALL_KEY).is_err());
    // the folder goes a few seconds later (the program could be running from it)
    let gone = (0..60).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(250));
        !gs_update::install_dir().exists()
    });
    assert!(gone, "program folder still there");
    let _ = std::fs::remove_dir_all(&root);
}
