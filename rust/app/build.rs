// Puts the GameShelf icon and version details into GameShelf.exe (the tray and Explorer read them from there).
fn main() {
    println!("cargo:rerun-if-changed=../../app.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../app.ico");
        res.set("ProductName", "GameShelf");
        res.set("FileDescription", "GameShelf");
        res.set("CompanyName", "GameShelf");
        if let Err(e) = res.compile() {
            panic!("couldn't add the icon: {e}");
        }
    }
}
