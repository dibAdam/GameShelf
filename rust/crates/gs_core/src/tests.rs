use super::*;

// The shape .NET's JavaScriptSerializer writes (escaped slashes in dates, nulls, a BOM).
const SAMPLE: &str = "\u{FEFF}{\"Games\":[{\"Id\":\"steam_1817070\",\"Name\":\"Marvel\\u0027s Spider-Man\",\"Source\":\"Steam\",\
\"LaunchTarget\":\"steam://rungameid/1817070\",\"LaunchArgs\":null,\"InstallDir\":\"D:\\\\Games\\\\Spider\",\"SteamAppId\":\"1817070\",\
\"ControllerMode\":\"PS4\",\"CoverPath\":null,\"HeroPath\":null,\"LogoPath\":null,\"HeaderPath\":null,\"CustomCover\":false,\
\"CustomHero\":false,\"CustomExe\":false,\"CustomName\":false,\"Hidden\":false,\"ArtworkTried\":true,\
\"LastPlayed\":\"\\/Date(1765580000000)\\/\",\"PlayMinutes\":125,\"Added\":\"\\/Date(1765000000000)\\/\",\
\"StoreAppId\":null,\"Description\":null,\"Developers\":null,\"Publishers\":null,\"ReleaseDate\":null,\"Genres\":null,\
\"Features\":[\"Single-player\"],\"Metacritic\":87,\"ControllerSupport\":\"full\",\"Screenshots\":[],\"InfoTried\":false,\
\"SizeBytes\":81234567890,\"SizeChecked\":null,\"Sessions\":[{\"Start\":\"\\/Date(1765579000000)\\/\",\"Minutes\":42}],\
\"TrailerUrl\":null,\"TrailerTried\":false,\"AccentColor\":\"2#c81e2a\",\"FutureField\":{\"x\":1}},\
{\"Id\":null,\"Name\":\"no id\"},{\"Id\":\"pc_x\",\"Name\":\"X\",\"ControllerMode\":\"weird\",\"Added\":\"\\/Date(-62135596800000)\\/\"}],\
\"ScanFolders\":[\"D:\\\\Games\"],\"FetchArtwork\":true,\"FoldersInitialized\":true,\"StartupMode\":\"bogus\",\
\"RunInBackground\":true,\"PadShortcut\":1024,\"KeyShortcut\":71,\"KeyMods\":3,\"SoundsOff\":false,\"MusicOff\":true,\
\"SoundVolume\":80,\"GpuBoost\":true,\"PowerBoost\":false,\"LightbarMatch\":true,\"Rumble\":true,\"Trailers\":true,\
\"TrailerSound\":false,\"AutoDetect\":true,\"BackupSaves\":true,\"Filter\":\"genre:Action\"}";

#[test]
fn reads_a_version_2_library() {
    let mut d = store::parse(SAMPLE.as_bytes()).expect("parses");
    store::normalize(&mut d);
    assert_eq!(d.games.len(), 2, "the game without an id is dropped");
    let g = &d.games[0];
    assert_eq!(g.name(), "Marvel's Spider-Man");
    assert!(g.is_ps4());
    assert_eq!(g.last_played.unwrap().timestamp_millis(), 1765580000000);
    assert_eq!(g.sessions[0].minutes, 42);
    assert!(g.genres.is_empty(), "null list reads as empty");
    assert_eq!(g.size_bytes, 81234567890);
    assert_eq!(d.games[1].controller_mode.as_deref(), Some("Xbox"));
    assert_eq!(d.games[1].added, dates::min_value());
    assert_eq!(d.startup_mode(), "Off");
    assert_eq!(d.filter(), "genre:Action");
    assert!(!d.power_boost && d.music_off && d.sound_volume == 80);
}

#[test]
fn writes_dates_and_unknown_fields_the_dotnet_way() {
    let mut d = store::parse(SAMPLE.as_bytes()).unwrap();
    store::normalize(&mut d);
    let out = store::to_json(&d).unwrap();
    assert!(out.contains(r#""LastPlayed":"\/Date(1765580000000)\/""#), "{out}");
    assert!(out.contains(r#""Start":"\/Date(1765579000000)\/""#));
    assert!(out.contains(r#""Added":"\/Date(-62135596800000)\/""#));
    assert!(out.contains(r#""SizeChecked":null"#));
    assert!(out.contains(r#""FutureField":{"x":1}"#), "unknown fields are kept");
    assert!(out.contains(r#""LaunchArgs":null"#), "nulls stay null");
    // and it reads back to the same thing
    let back = store::parse(out.as_bytes()).unwrap();
    assert_eq!(store::to_json(&back).unwrap(), out);
}

#[test]
fn missing_fields_take_the_csharp_defaults() {
    let d = store::parse(b"{}").unwrap();
    assert!(d.fetch_artwork && d.gpu_boost && d.power_boost && d.lightbar_match && d.rumble);
    assert!(d.trailers && d.auto_detect && d.backup_saves && !d.trailer_sound);
    assert_eq!(d.sound_volume, 60);
    assert_eq!(d.filter(), "All");
    assert_eq!(d.startup_mode(), "Off");
}

#[test]
fn save_and_load_round_trip_with_bom() {
    let dir = std::env::temp_dir().join(format!("gs_core_test_{}", std::process::id()));
    let p = dir.join("library.json");
    let mut d = LibraryData::default();
    d.games.push(GameEntry { id: Some("a".into()), name: Some("A".into()), ..Default::default() });
    store::save_to(&d, &p).unwrap();
    let bytes = fs::read(&p).unwrap();
    assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
    let back = store::load_from(&p);
    assert_eq!(back.games[0].name(), "A");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn hash_and_safe_match_csharp() {
    // FNV-1a over UTF-16, same values C# produces
    assert_eq!(util::hash(Some("")), 2166136261);
    assert_eq!(util::hash(Some("a")), 0xE40C292C);
    assert_eq!(util::safe(Some("Marvel's Spider-Man 2")), "Marvel_s_Spider_Man_2");
    assert_eq!(util::safe(None), "x");
}

#[test]
fn reads_the_real_library_if_present() {
    // the staged copy from the repo, and the installed one: both must load without being treated as broken
    for p in [
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../stage/data/library.json"),
        store::file_path(),
    ] {
        if let Ok(bytes) = fs::read(&p) {
            let d = store::parse(&bytes).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            let out = store::to_json(&d).unwrap();
            let again = store::to_json(&store::parse(out.as_bytes()).unwrap()).unwrap();
            assert_eq!(out, again, "{} round-trips", p.display());
            eprintln!("{}: {} games", p.display(), d.games.len());
        }
    }
}
