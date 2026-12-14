//! The command-line modes of this crate, as GameShelf.exe routes them (Program.cs in version 2):
//! `modes --uninstall-plan <report>`, `modes --uninstall-selftest <report> <work folder>`,
//! `modes --elevated-delete <list file>`.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let at = |flag: &str| args.iter().position(|a| a == flag);
    let code = if let Some(i) = at("--elevated-delete").filter(|i| i + 1 < args.len()) {
        gs_uninstall::elevated_delete(&args[i + 1])
    } else if let Some(i) = at("--uninstall-plan").filter(|i| i + 1 < args.len()) {
        gs_uninstall::selftest::dry_run(&args[i + 1])
    } else if let Some(i) = at("--uninstall-selftest").filter(|i| i + 2 < args.len()) {
        gs_uninstall::selftest::run(&args[i + 1], &args[i + 2])
    } else {
        eprintln!("usage: modes --uninstall-plan <report> | --uninstall-selftest <report> <work> | --elevated-delete <list>");
        1
    };
    std::process::exit(code);
}
