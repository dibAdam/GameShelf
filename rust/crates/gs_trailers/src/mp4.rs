//! Just enough of the MP4 box structure to know how long a joined trailer file plays. The files are an init
//! segment plus the first fragments of a longer stream, so the header's duration (when there is one) is the
//! whole trailer's; the real length is the sum of the fragments' sample durations.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// The first track's media length in 100 ns units: from the first fragment's decode time to the end of the
/// last sample. None when the file isn't a fragmented MP4 this understands.
pub fn fragmented_length(path: &str) -> Option<i64> {
    let mut f = File::open(path).ok()?;
    let file_len = f.metadata().ok()?.len();
    let mut st = State::default();
    let mut pos = 0u64;
    while pos + 8 <= file_len {
        f.seek(SeekFrom::Start(pos)).ok()?;
        let (kind, size, header) = read_header(&mut f, file_len - pos)?;
        match &kind {
            b"moov" | b"moof" if size <= 64 * 1024 * 1024 => {
                let mut body = vec![0u8; (size - header) as usize];
                f.read_exact(&mut body).ok()?;
                if &kind == b"moov" {
                    st.moov(&body);
                } else {
                    st.moof(&body);
                }
            }
            _ => {}
        }
        pos += size;
    }
    let scale = st.timescale? as i128;
    let (start, end) = (st.first_decode?, st.end_decode?);
    if scale == 0 || end <= start {
        return None;
    }
    Some(((end - start) as i128 * 10_000_000 / scale) as i64)
}

#[derive(Default)]
struct State {
    track_id: Option<u32>,
    timescale: Option<u32>,
    default_duration: u32,
    first_decode: Option<u64>,
    end_decode: Option<u64>,
}

fn read_header(f: &mut File, left: u64) -> Option<([u8; 4], u64, u64)> {
    let mut h = [0u8; 8];
    f.read_exact(&mut h).ok()?;
    let mut size = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
    let kind = [h[4], h[5], h[6], h[7]];
    let mut header = 8;
    if size == 1 {
        let mut l = [0u8; 8];
        f.read_exact(&mut l).ok()?;
        size = u64::from_be_bytes(l);
        header = 16;
    } else if size == 0 {
        size = left;
    }
    if size < header || size > left {
        return None;
    }
    Some((kind, size, header))
}

/// The boxes inside `data`: (type, body).
fn boxes(data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut pos = 0usize;
    std::iter::from_fn(move || {
        if pos + 8 > data.len() {
            return None;
        }
        let mut size = u32::from_be_bytes(data[pos..pos + 4].try_into().ok()?) as usize;
        let kind: [u8; 4] = data[pos + 4..pos + 8].try_into().ok()?;
        let mut header = 8;
        if size == 1 {
            size = usize::try_from(u64::from_be_bytes(data.get(pos + 8..pos + 16)?.try_into().ok()?)).ok()?;
            header = 16;
        } else if size == 0 {
            size = data.len() - pos;
        }
        if size < header || pos + size > data.len() {
            return None;
        }
        let body = &data[pos + header..pos + size];
        pos += size;
        Some((kind, body))
    })
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data).find(|(k, _)| k == kind).map(|(_, b)| b)
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(d: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(d.get(at..at + 8)?.try_into().ok()?))
}

impl State {
    fn moov(&mut self, moov: &[u8]) {
        let Some(trak) = child(moov, b"trak") else { return };
        if let Some(tkhd) = child(trak, b"tkhd") {
            // version 0: 4 flags + 4 created + 4 modified, then the id; version 1: 8-byte dates
            let at = if tkhd.first() == Some(&1) { 20 } else { 12 };
            self.track_id = u32_at(tkhd, at);
        }
        if let Some(mdhd) = child(trak, b"mdia").and_then(|m| child(m, b"mdhd")) {
            let at = if mdhd.first() == Some(&1) { 20 } else { 12 };
            self.timescale = u32_at(mdhd, at);
        }
        if let Some(mvex) = child(moov, b"mvex") {
            for (k, b) in boxes(mvex) {
                if &k == b"trex" && u32_at(b, 4) == self.track_id {
                    self.default_duration = u32_at(b, 12).unwrap_or(0);
                }
            }
        }
    }

    fn moof(&mut self, moof: &[u8]) {
        for (k, traf) in boxes(moof) {
            if &k != b"traf" {
                continue;
            }
            let Some(tfhd) = child(traf, b"tfhd") else { continue };
            let flags = u32_at(tfhd, 0).unwrap_or(0) & 0x00FF_FFFF;
            let id = u32_at(tfhd, 4);
            if self.track_id.is_some() && id != self.track_id {
                continue;
            }
            let mut at = 8;
            if flags & 0x01 != 0 {
                at += 8; // base data offset
            }
            if flags & 0x02 != 0 {
                at += 4; // sample description index
            }
            let mut default = self.default_duration;
            if flags & 0x08 != 0 {
                default = u32_at(tfhd, at).unwrap_or(default);
            }
            let base = match child(traf, b"tfdt") {
                Some(t) if t.first() == Some(&1) => u64_at(t, 4),
                Some(t) => u32_at(t, 4).map(u64::from),
                None => None,
            };
            let mut decode = base.or(self.end_decode).unwrap_or(0);
            if self.first_decode.is_none() {
                self.first_decode = Some(decode);
            }
            for (k, trun) in boxes(traf) {
                if &k != b"trun" {
                    continue;
                }
                let flags = u32_at(trun, 0).unwrap_or(0) & 0x00FF_FFFF;
                let count = u32_at(trun, 4).unwrap_or(0) as usize;
                let mut at = 8;
                if flags & 0x01 != 0 {
                    at += 4; // data offset
                }
                if flags & 0x04 != 0 {
                    at += 4; // first sample flags
                }
                let per = [0x100, 0x200, 0x400, 0x800].iter().filter(|&&b| flags & b != 0).count() * 4;
                for i in 0..count {
                    let d = if flags & 0x100 != 0 { u32_at(trun, at + i * per).unwrap_or(0) } else { default };
                    decode += d as u64;
                }
            }
            self.end_decode = Some(self.end_decode.map_or(decode, |e| e.max(decode)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(body);
        v
    }

    fn be(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_be_bytes()).collect()
    }

    /// init segment: track 1, timescale 30000, default duration 1001 (29.97 fps)
    fn init() -> Vec<u8> {
        let tkhd = bx(b"tkhd", &be(&[0, 0, 0, 1, 0, 0]));
        let mdhd = bx(b"mdhd", &be(&[0, 0, 0, 30000, 0, 0]));
        let trak = bx(b"trak", &[tkhd, bx(b"mdia", &mdhd)].concat());
        let trex = bx(b"trex", &be(&[0, 1, 1, 1001, 0, 0]));
        [bx(b"ftyp", b"iso5"), bx(b"moov", &[bx(b"mvhd", &[0; 100]), trak, bx(b"mvex", &trex)].concat())].concat()
    }

    fn fragment(decode_time: Option<u32>, trun: Vec<u8>) -> Vec<u8> {
        let mut traf = bx(b"tfhd", &be(&[0x020000, 1]));
        if let Some(t) = decode_time {
            traf.extend(bx(b"tfdt", &be(&[0, t])));
        }
        traf.extend(bx(b"trun", &trun));
        [bx(b"sidx", &[0; 24]), bx(b"moof", &bx(b"traf", &traf)), bx(b"mdat", &[0; 50])].concat()
    }

    #[test]
    fn sums_fragment_durations() {
        let path = std::env::temp_dir().join(format!("gs_trailers_mp4_{}.mp4", std::process::id()));
        // fragment 1: 90 samples with the default duration; fragment 2: 3 samples with their own durations
        // (flags 0x301: data offset, duration and size per sample)
        let f1 = fragment(Some(0), be(&[0x000001, 90, 0]));
        let f2 = fragment(Some(90 * 1001), be(&[0x000301, 3, 0, 1001, 10, 1001, 10, 2002, 10]));
        std::fs::write(&path, [init(), f1, f2].concat()).unwrap();
        let len = fragmented_length(path.to_str().unwrap()).unwrap();
        // 94 frames of 1001/30000 s
        assert_eq!(len, (94i128 * 1001 * 10_000_000 / 30000) as i64);

        // without tfdt the fragments follow each other; a file without fragments has no length
        let f1 = fragment(None, be(&[0x000001, 30, 0]));
        let f2 = fragment(None, be(&[0x000001, 30, 0]));
        std::fs::write(&path, [init(), f1, f2].concat()).unwrap();
        assert_eq!(fragmented_length(path.to_str().unwrap()), Some((60i128 * 1001 * 10_000_000 / 30000) as i64));
        std::fs::write(&path, init()).unwrap();
        assert_eq!(fragmented_length(path.to_str().unwrap()), None);
        std::fs::write(&path, b"garbage").unwrap();
        assert_eq!(fragmented_length(path.to_str().unwrap()), None);
        let _ = std::fs::remove_file(&path);
        assert_eq!(fragmented_length("Z:\\missing.mp4"), None);
    }
}
