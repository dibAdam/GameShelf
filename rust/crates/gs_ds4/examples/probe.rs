//! Read-only look at this PC: DS4Windows, the DualShock 4 (battery), Xbox pads, GameShelf windows.
//! Sends nothing to the controller and changes nothing in DS4Windows.
use gs_ds4::{agent, ds4, xinput, Controller};

fn main() {
    println!("ds4 exe = {:?}", ds4::exe());
    println!("installed = {} running = {}", ds4::installed(), ds4::running());
    println!("status = {:?}", ds4::read_status());
    println!("health = {:?}", ds4::read_health());
    println!("log write time = {:?}", ds4::log_write_time());
    for (p, v, pid) in gs_ds4::controller::hid_devices() {
        println!("hid {v:04x}:{pid:04x} {p}");
    }
    println!("device = {:?}", gs_ds4::controller::probe_device());
    let c = Controller::instance();
    let t = std::time::Instant::now();
    c.refresh_battery();
    println!(
        "refresh_battery ({} ms): found={} bluetooth={} battery={} charging={}",
        t.elapsed().as_millis(),
        c.found(),
        c.bluetooth(),
        c.battery(),
        c.charging()
    );
    for i in 0..4 {
        println!("xinput {i}: {:?}", xinput::try_get(i));
    }
    println!("agent running = {}", agent::is_running());
    println!("ui window = {}", agent::find_ui_window());
    let args: Vec<String> = vec!["--ds4-health".into(), std::env::args().nth(1).unwrap_or_else(|| "health-v3.txt".into())];
    println!("ds4_health_cli -> {}", gs_ds4::cli::ds4_health_cli(&args));
}
