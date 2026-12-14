//! A real download from Steam into a temp folder, compared byte for byte with the files version 2 put in the
//! cache for the same game. Needs the network, so it only runs when asked:
//!     cargo test -p gs_trailers --test download -- --ignored --nocapture

mod common;

use gs_trailers::{trailers, Player};
use std::fs;
use std::time::Duration;

#[test]
#[ignore]
fn downloads_like_v2() {
    let dir = std::env::temp_dir().join(format!("gs_trailers_dl_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let id = "1817190";
    let t = std::time::Instant::now();
    let got = trailers::get_in(&dir, id).expect("the game has a trailer");
    eprintln!("downloaded in {:.1} s: {got:?}", t.elapsed().as_secs_f64());
    assert_eq!(got.video, dir.join("1817190.mp4").to_string_lossy());
    assert_eq!(got.audio.as_deref(), Some(&*dir.join("1817190.m4a").to_string_lossy()));
    assert!(!dir.join("1817190.mp4.partial").exists() && !dir.join("1817190.m4a.partial").exists());
    let v2 = trailers::dir();
    for ext in ["mp4", "m4a"] {
        let mine = fs::read(dir.join(format!("{id}.{ext}"))).unwrap();
        match fs::read(v2.join(format!("{id}.{ext}"))) {
            Ok(theirs) => assert!(mine == theirs, "{id}.{ext} differs from version 2's ({} vs {} bytes)", mine.len(), theirs.len()),
            Err(_) => eprintln!("version 2 has no {id}.{ext} to compare with"),
        }
    }
    // the second time it comes from the cache
    let t = std::time::Instant::now();
    assert_eq!(trailers::get_in(&dir, id), Some(got.clone()));
    assert!(t.elapsed() < Duration::from_millis(200));

    // and it plays
    let mut p = Player::open(&got.video, got.audio.as_deref(), 0.0).unwrap();
    assert!(common::wait_until(Duration::from_secs(5), || p.first_frame_ready()));
    let f = p.take_frame().unwrap();
    assert_eq!((f.width, f.height), (1280, 720));
    drop(p);

    // a game without trailers gets the .none marker and isn't asked again
    let none_id = "1665460";
    if trailers::get_in(&dir, none_id).is_none() {
        assert!(dir.join(format!("{none_id}.none")).is_file());
    }
    std::thread::sleep(Duration::from_millis(300));
    let _ = fs::remove_dir_all(&dir);
}
