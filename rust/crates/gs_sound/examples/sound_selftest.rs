//! `cargo run -p gs_sound --example sound_selftest -- <report file>`: the `--sound-selftest` mode on its own.
fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "sound-selftest.txt".into());
    std::process::exit(gs_sound::sound_selftest_cli(&out));
}
