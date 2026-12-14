//! Compares the synthesized samples with version 2's, dumped from GameShelf.exe (bank0.f32 .. bank9.f32 and
//! ambient.f32: raw little-endian floats from Synth.BuildBank(44100) / Synth.Ambient(44100), called through
//! reflection). Run with `GS_SOUND_REF=<dir> cargo test -p gs_sound -- --ignored`.

fn read(path: &std::path::Path) -> Vec<f32> {
    let b = std::fs::read(path).expect("reference file");
    b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect()
}

fn compare(name: &str, ours: &[f32], theirs: &[f32]) -> (usize, f32) {
    assert_eq!(ours.len(), theirs.len(), "{name}: length");
    let mut differ = 0;
    let mut max = 0f32;
    for (a, b) in ours.iter().zip(theirs) {
        if a.to_bits() != b.to_bits() {
            differ += 1;
            max = max.max((a - b).abs());
        }
    }
    println!("{name:<8} {} samples, {differ} not bit-identical, largest difference {max:e}", ours.len());
    (differ, max)
}

#[test]
#[ignore]
fn samples_match_version_2() {
    let Ok(dir) = std::env::var("GS_SOUND_REF") else { return };
    let dir = std::path::PathBuf::from(dir);
    let bank = gs_sound::synth::build_bank(44100);
    let mut worst = 0f32;
    for s in gs_sound::Snd::ALL {
        let theirs = read(&dir.join(format!("bank{}.f32", s as usize)));
        worst = worst.max(compare(s.name(), &bank[s as usize], &theirs).1);
    }
    let amb = gs_sound::synth::ambient(44100);
    worst = worst.max(compare("Ambient", &amb, &read(&dir.join("ambient.f32"))).1);
    assert!(worst < 1e-5, "largest difference {worst}");
}
