// Puts the GameShelf icon and version details into GameShelf.exe (the tray and Explorer read them from there).
// The version comes from the VERSION file at the top of the repository, like the updater's.
fn main() {
    println!("cargo:rerun-if-changed=../../app.ico");
    println!("cargo:rerun-if-changed=../../VERSION");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let text = std::fs::read_to_string("../../VERSION").expect("the VERSION file");
        let v = text.trim();
        let n: Vec<u64> = v.split('.').map(|p| p.parse().expect("VERSION must look like 3.1.0")).collect();
        assert!(n.len() == 3, "VERSION must look like 3.1.0");
        let packed = (n[0] << 48) | (n[1] << 32) | (n[2] << 16);
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../app.ico");
        res.set("ProductName", "GameShelf");
        res.set("FileDescription", "GameShelf");
        res.set("CompanyName", "GameShelf");
        res.set("FileVersion", v);
        res.set("ProductVersion", v);
        res.set_version_info(winresource::VersionInfo::FILEVERSION, packed);
        res.set_version_info(winresource::VersionInfo::PRODUCTVERSION, packed);
        if let Err(e) = res.compile() {
            panic!("couldn't add the icon: {e}");
        }
    }
}
