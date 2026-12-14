//! Runs the command-line modes or prints a raw scan: `scan_cli scan-only | fetch-info | raw <folders...>`.
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("scan-only") => std::process::exit(gs_scan::scan_only_cli()),
        Some("fetch-info") => std::process::exit(gs_scan::fetch_info_cli()),
        Some("raw") => {
            let folders: Vec<String> =
                if a.len() > 1 { a[1..].to_vec() } else { gs_scan::default_folders() };
            println!("drives={:?} default={:?} steam={:?}", gs_scan::fixed_drives(), gs_scan::default_folders(), gs_scan::steam_path());
            for g in gs_scan::scan_all(&folders).found {
                println!("{} | {} | {} | {} | {} | {} | {}", gs_core::s(&g.id), gs_core::s(&g.name), gs_core::s(&g.source),
                    gs_core::s(&g.launch_target), gs_core::s(&g.launch_args), gs_core::s(&g.install_dir), gs_core::s(&g.steam_app_id));
            }
        }
        _ => eprintln!("usage: scan_cli scan-only | fetch-info | raw [folders...]"),
    }
}
