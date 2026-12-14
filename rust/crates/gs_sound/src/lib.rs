//! GameShelf's UI sounds and ambient music (Sound.cs in version 2): the synthesizer, the waveOut mixer and
//! the `Sfx` front end the screens call.

pub mod mixer;
pub mod random;
pub mod sfx;
pub mod synth;

pub use mixer::Mixer;
pub use random::DotNetRandom;
pub use sfx::{
    bank_bytes, duck, music_on, next_volume_step, play, play_pan, play_with, set_active, set_music_on, set_sounds_on,
    set_volume, set_volume_percent, shutdown, sounds_on, start, start_from_library, suspend, volume, Snd,
};

use std::fmt::Write as _;
use std::time::Instant;

/// `--sound-selftest <file>`: builds every sound silently and reports its length and levels (for checking the
/// synth without speakers), in the same layout as version 2. Always returns 0.
pub fn sound_selftest_cli(out_file: &str) -> i32 {
    let text = sound_selftest_report();
    // File.WriteAllText: UTF-8 without a byte-order mark
    if let Err(e) = std::fs::write(out_file, text) {
        gs_core::log::err("Program.SoundSelfTest", &e);
    }
    0
}

/// The text `sound_selftest_cli` writes.
pub fn sound_selftest_report() -> String {
    let mut sb = String::new();
    let sw = Instant::now();
    let bank = synth::build_bank(44100);
    let _ = write!(sb, "bank built in {} ms\r\n", sw.elapsed().as_millis());
    for s in Snd::ALL {
        let _ = write!(sb, "{}\r\n", stats(s.name(), bank.get(s as usize).map(|v| v.as_slice())));
    }
    let sw = Instant::now();
    let amb = synth::ambient(44100);
    let _ = write!(sb, "ambient built in {} ms\r\n", sw.elapsed().as_millis());
    let _ = write!(sb, "{}\r\n", stats("Ambient", Some(&amb)));
    // loop seam: the jump from the last frame back to the first should be tiny
    if amb.len() >= 2 {
        let n = amb.len();
        let _ = write!(
            sb,
            "ambient seam jump L={} R={}\r\n",
            net_fixed_f32((amb[n - 2] - amb[0]).abs(), 4),
            net_fixed_f32((amb[n - 1] - amb[1]).abs(), 4)
        );
    }
    let m = Mixer::new(44100);
    let opened = m.open();
    let _ = write!(sb, "audio device opened: {}\r\n", if opened { "True" } else { "False" });
    if opened {
        m.close();
    }
    sb
}

/// Program.Stats: `{0,-8} {1,6:0.000}s  peak {2:0.000}  rms {3:0.0000}  bad {4}`
fn stats(name: &str, d: Option<&[f32]>) -> String {
    let Some(d) = d else { return format!("{name}: null") };
    let (mut peak, mut sum, mut bad) = (0f64, 0f64, 0);
    for &v in d {
        if !v.is_finite() {
            bad += 1;
            continue;
        }
        peak = peak.max(v.abs() as f64);
        sum += (v * v) as f64;
    }
    format!(
        "{:<8} {:>6}s  peak {}  rms {}  bad {}",
        name,
        net_fixed(d.len() as f64 / 2.0 / 44100.0, 3),
        net_fixed(peak, 3),
        net_fixed((sum / (d.len().max(1) as f64)).sqrt(), 4),
        bad
    )
}

/// .NET Framework's double.ToString("0.000"): the number to 15 significant digits, then rounded half up.
pub fn net_fixed(v: f64, decimals: usize) -> String {
    dotnet_fixed(v, decimals, 15)
}

/// .NET Framework's float.ToString("0.0000"): the number to 7 significant digits, then rounded half up.
pub fn net_fixed_f32(v: f32, decimals: usize) -> String {
    dotnet_fixed(v as f64, decimals, 7)
}

fn dotnet_fixed(v: f64, decimals: usize, precision: usize) -> String {
    if !v.is_finite() {
        return if v.is_nan() { "NaN".into() } else if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    // significant digits and the power of ten of the first one
    let sci = format!("{:.*e}", precision - 1, v.abs());
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i64 = exp.parse().unwrap_or(0);
    let mut digits: Vec<u8> = mant.bytes().filter(u8::is_ascii_digit).map(|b| b - b'0').collect();
    if digits.iter().all(|&d| d == 0) {
        digits.clear();
    }
    // digit i stands for 10^(exp - i); keep those down to 10^-decimals
    let keep = exp + 1 + decimals as i64;
    let mut int_exp = exp; // power of ten of digits[0]
    if keep <= 0 {
        let round_up = keep == 0 && digits.first().is_some_and(|&d| d >= 5);
        digits = if round_up { vec![1] } else { Vec::new() };
        int_exp = -(decimals as i64);
    } else if (keep as usize) < digits.len() {
        let up = digits[keep as usize] >= 5;
        digits.truncate(keep as usize);
        if up {
            let mut i = digits.len();
            loop {
                if i == 0 {
                    digits.insert(0, 1);
                    int_exp += 1;
                    break;
                }
                i -= 1;
                if digits[i] == 9 {
                    digits[i] = 0;
                } else {
                    digits[i] += 1;
                    break;
                }
            }
        }
    }
    // write out: integer part then decimals
    let digit_at = |p: i64| -> u8 {
        let i = int_exp - p;
        if i >= 0 && (i as usize) < digits.len() {
            digits[i as usize]
        } else {
            0
        }
    };
    let mut s = String::new();
    let top = int_exp.max(0);
    for p in (0..=top).rev() {
        s.push((b'0' + digit_at(p)) as char);
    }
    let s = s.trim_start_matches('0').to_string();
    let mut s = if s.is_empty() { "0".to_string() } else { s };
    if decimals > 0 {
        s.push('.');
        for p in 1..=decimals as i64 {
            s.push((b'0' + digit_at(-p)) as char);
        }
    }
    let nonzero = digits.iter().any(|&d| d != 0);
    if v < 0.0 && nonzero {
        s.insert(0, '-');
    }
    s
}

#[cfg(test)]
#[allow(clippy::excessive_precision)]
mod tests {
    use super::*;

    #[test]
    fn dotnet_number_format() {
        assert_eq!(net_fixed(0.2000000029802322, 3), "0.200");
        assert_eq!(net_fixed(24.0, 3), "24.000");
        assert_eq!(net_fixed(0.29251700680272107, 3), "0.293");
        assert_eq!(net_fixed(0.0, 4), "0.0000");
        assert_eq!(net_fixed(0.00005, 4), "0.0001"); // half up
        assert_eq!(net_fixed(9.9996, 3), "10.000");
        assert_eq!(net_fixed(0.0004999, 3), "0.000");
        assert_eq!(net_fixed(123.4565, 3), "123.457");
        assert_eq!(net_fixed(-1.5, 1), "-1.5");
        // a float goes through 7 digits first: 0.00014999999 -> 0.0001500000 -> rounds up
        assert_eq!(net_fixed_f32(0.000149999_99f32, 4), "0.0002");
        assert_eq!(format!("{:>6}", net_fixed(1.392, 3)), " 1.392");
    }

    #[test]
    fn stats_layout() {
        let d = vec![0.5f32, -0.5, 0.25, f32::NAN];
        assert_eq!(stats("Move", Some(&d)), "Move      0.000s  peak 0.500  rms 0.3750  bad 1");
        assert_eq!(stats("Ambient", None), "Ambient: null");
    }
}
