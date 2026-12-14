fn main() {
    let h = gs_ds4::agent::find_ui_window();
    println!("find_ui_window = {h} title = {:?}", if h != 0 { gs_ds4::agent::window_text(h) } else { String::new() });
}
