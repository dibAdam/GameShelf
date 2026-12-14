# GameShelf 3 (Rust): porting rules

Version 3 is a faithful port of version 2 (C#, in `../src`). The user switches between versions, so v3 must
behave the same and read/write the same files, registry values and command-line flags. Where v2 has a bug that is
obvious, fix it and say so in your report; otherwise do not "improve" behaviour.

## Layout
* `crates/gs_core` — shared: `GameEntry`, `LibraryData`, `PlaySession`, `store` (library.json, .NET-compatible),
  `log::error / log::err`, `util::{exists, file_exists, safe, hash}`, `exes::{collect, exe_names, best_exe, norm,
  initials, clean_name, excluded_exe, skip_dir, is_reparse_point, file_name, file_stem}`, `fmt::{size, duration,
  net_round}`, `exe_path()`, `record_session()`, `local_app_data()`, `s()` / `empty()` for `Option<String>`.
  Read it before writing code. Do not edit it: if you need something there, put it in your crate and mention it.
* `crates/<your crate>` — one library crate per area, one module per C# class, C# names in snake_case
  (`Scanner.ScanAll` -> `scanner::scan_all`). Re-export the public API from `lib.rs`.
* `app` — the GameShelf.exe binary (UI and command-line modes). Not yours to edit.

## Rules
* Read the whole C# file(s) you port before writing, and port every public member and every behaviour:
  same regexes, thresholds, timeouts, URLs, User-Agent strings, file names, registry paths, text shown to the user.
* C# `catch { }` -> ignore the error. `catch (Exception ex) { Log.Error(ex); }` -> `gs_core::log::err("Class.Method", &e)`.
* Never panic: no `unwrap()`/`expect()` on anything that can fail at run time (IO, parsing, registry, network, FFI).
  GameShelf must never crash.
* Everything is blocking and `Send`; the UI calls slow functions from worker threads. Shared state uses
  `std::sync::{Mutex, OnceLock}`.
* Preferred crates (`cargo add` inside your crate dir): `windows` (Win32 APIs; enable only the features you use),
  `winreg` (registry), `ureq` (HTTP, blocking, rustls), `serde`/`serde_json`, `regex`, `image` (png/jpeg),
  `zip`. Keep dependencies few.
* `Option<String>` fields mirror C# nullable strings: keep null vs "" the way C# did.

## Building (important)
* If the checkout path is long, the MSVC linker fails (LNK1104). Then build with a short target folder, for
  example `export CARGO_TARGET_DIR=C:/gs-target` (bash), before `cargo build/test/clippy`.
* Other ports are being written in the same workspace at the same time. Only touch files in your own crate
  directory. If cargo waits for a lock, let it wait. Build/test only your package (`-p`).
* `cargo clippy -p <crate> -- -D warnings` and `cargo test -p <crate>` must pass when you finish.

## Testing
* Unit-test pure logic (parsers, maths, path rules) against values worked out from the C# code.
* Version 2 is built at `../out/GameShelf.exe`; its test modes (see `../src/Program.cs`) can be used to compare
  outputs when they only read.
* Never run anything that deletes the user's files, uninstalls or launches games, changes Windows settings
  (other than inside a temp folder you created), or kills processes you didn't start.
* The shell's %LOCALAPPDATA% and HKCU are a private sandbox copy; HKLM, processes and devices are real.
* Don't commit to git.
