//! AV1 video out of an MPEG-TS, which FFmpeg writes but does not read back.
//!
//! Two ways of packing it are in use, both in PES packets of stream type 0x06 (private data):
//! - FFmpeg and programs built on it (OBS...) put the plain OBUs of a picture in a PES packet and
//!   say nowhere that this is AV1, so it has to be recognized by its content.
//! - AOM's "Carriage of AV1 in MPEG-2 TS" announces it with the registration `AV01`, puts the
//!   start code 00 00 01 before every OBU and escapes these bytes inside.
//!
//! The pictures are passed on as an IVF stream, which every FFmpeg with an AV1 decoder reads.

const OBU_SEQUENCE_HEADER: u8 = 1;
const OBU_TEMPORAL_DELIMITER: u8 = 2;
const OBU_TILE_LIST: u8 = 8;
const OBU_PADDING: u8 = 15;
const START_CODE: [u8; 3] = [0, 0, 1];
/// Largest picture taken; a longer one means the packet boundaries were lost.
const MAX_PICTURE: usize = 4 << 20;

/// Position of the PES payload, if this is the start of a PES packet with a full header.
pub fn pes_payload(pes: &[u8]) -> Option<usize> {
    let start = 9 + *pes.get(8)? as usize;
    (pes.starts_with(&START_CODE) && pes[6] & 0xC0 == 0x80).then_some(start)
}

/// OBU header: (type, header length, has a size field), if these bytes can be one.
fn obu_header(b: &[u8]) -> Option<(u8, usize, bool)> {
    let &h = b.first()?;
    let kind = (h >> 3) & 15;
    let known = (OBU_SEQUENCE_HEADER..=OBU_TILE_LIST).contains(&kind) || kind == OBU_PADDING;
    // The top bit is always 0, the lowest one reserved.
    (h & 0x81 == 0 && known).then_some((kind, if h & 4 != 0 { 2 } else { 1 }, h & 2 != 0))
}

/// Little-endian base-128 number and its length.
fn leb128(b: &[u8]) -> Option<(usize, usize)> {
    let mut value = 0;
    for (i, &x) in b.iter().take(4).enumerate() {
        value |= ((x & 0x7F) as usize) << (7 * i);
        if x & 0x80 == 0 {
            return Some((value, i + 1));
        }
    }
    None
}

/// Whether the beginning of a PES payload looks like AV1. Sure only for several packets in a row.
pub fn looks_like_av1(payload: &[u8]) -> bool {
    let unit = payload.strip_prefix(&START_CODE);
    let mut b = unit.unwrap_or(payload);
    let Some((kind, header, sized)) = obu_header(b) else { return false };
    if !sized {
        // Only the start code tells where such an OBU ends.
        return unit.is_some();
    }
    let Some((size, n)) = b.get(header..).and_then(leb128) else { return false };
    if kind == OBU_TEMPORAL_DELIMITER {
        // Always empty, with a picture behind it.
        b = &b[header + n..];
        let b = b.strip_prefix(&START_CODE).unwrap_or(b);
        return size == 0 && obu_header(b).is_some_and(|(k, ..)| k != OBU_TEMPORAL_DELIMITER);
    }
    size > 0
}

/// One picture as plain OBUs with size fields, and whether decoding can start with it.
/// None if the bytes are not a whole number of OBUs.
fn unpack(payload: &[u8]) -> Option<(Vec<u8>, bool)> {
    let mut out = Vec::with_capacity(payload.len());
    let mut has_sequence = false;
    let mut add = |obu: &[u8]| -> Option<usize> {
        let (kind, header, sized) = obu_header(obu)?;
        let (size, n) = if sized { leb128(obu.get(header..)?)? } else { (obu.len().checked_sub(header)?, 0) };
        let body = obu.get(header + n..header + n + size)?;
        has_sequence |= kind == OBU_SEQUENCE_HEADER;
        // IVF separates the pictures itself.
        if kind != OBU_TEMPORAL_DELIMITER {
            out.push(obu[0] | 2);
            out.extend_from_slice(&obu[1..header]);
            let mut rest = size;
            while rest > 0x7F {
                out.push(rest as u8 | 0x80);
                rest >>= 7;
            }
            out.push(rest as u8);
            out.extend_from_slice(body);
        }
        Some(header + n + size)
    };
    if let Some(units) = payload.strip_prefix(&START_CODE) {
        let mut rest = units;
        while !rest.is_empty() {
            let end = rest.windows(3).position(|w| w == START_CODE).unwrap_or(rest.len());
            add(&unescape(&rest[..end]))?;
            rest = rest.get(end + 3..).unwrap_or(&[]);
        }
    } else {
        let mut at = 0;
        while at < payload.len() {
            // Without start codes an OBU of unknown size could swallow the ones behind it.
            obu_header(&payload[at..]).filter(|h| h.2)?;
            at += add(&payload[at..])?;
        }
    }
    (!out.is_empty()).then_some((out, has_sequence))
}

/// Takes out the 03 put after two zero bytes to keep start codes from appearing in the data.
fn unescape(unit: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(unit.len());
    let mut zeros = 0;
    for &b in unit {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

/// Collects the pictures of one PID.
pub struct Demuxer {
    pid: u16,
    pes: Vec<u8>,
    /// A PES packet is being collected and none of its packets is missing.
    whole: bool,
    counter: Option<u8>,
    /// Pictures passed on; None until the first one that can be decoded by itself.
    pictures: Option<u64>,
}

impl Demuxer {
    pub fn new(pid: u16) -> Self {
        Self { pid, pes: Vec::new(), whole: false, counter: None, pictures: None }
    }

    pub fn pid(&self) -> u16 {
        self.pid
    }

    /// The next output is the start of a new IVF stream.
    pub fn restart(&mut self) {
        self.pictures = None;
    }

    /// Takes 188-byte TS packets and appends the complete pictures to `ivf`.
    pub fn push(&mut self, packets: &[u8], ivf: &mut Vec<u8>) {
        for p in packets.chunks_exact(188) {
            if (((p[1] & 0x1F) as u16) << 8) | p[2] as u16 != self.pid || p[3] & 0x10 == 0 {
                continue;
            }
            let counter = p[3] & 15;
            let last = self.counter.replace(counter);
            if last == Some(counter) {
                // Packets may be sent twice.
                continue;
            }
            let start = if p[3] & 0x20 != 0 { 5 + p[4] as usize } else { 4 };
            let payload = p.get(start..).unwrap_or(&[]);
            let gap = p[1] & 0x80 != 0 || last.is_some_and(|l| (l + 1) & 15 != counter);
            if p[1] & 0x40 != 0 {
                if gap {
                    self.whole = false;
                }
                self.finish(ivf);
                self.whole = p[1] & 0x80 == 0;
            } else if gap {
                self.whole = false;
            }
            if self.whole {
                self.pes.extend_from_slice(payload);
                self.whole = self.pes.len() <= MAX_PICTURE;
            }
            // With its length given, the picture need not wait for the next one.
            let length = self.pes.get(4..6).map_or(0, |l| u16::from_be_bytes([l[0], l[1]]) as usize);
            if length > 0 && self.pes.len() >= 6 + length {
                self.pes.truncate(6 + length);
                self.finish(ivf);
            }
        }
    }

    /// Passes on the PES packet collected so far.
    fn finish(&mut self, ivf: &mut Vec<u8>) {
        let pes = std::mem::take(&mut self.pes);
        if !std::mem::take(&mut self.whole) {
            return;
        }
        let Some(payload) = pes_payload(&pes).and_then(|at| pes.get(at..)) else { return };
        let Some((picture, has_sequence)) = unpack(payload) else { return };
        let number = match self.pictures {
            Some(n) => n,
            None if has_sequence => {
                ivf.extend_from_slice(b"DKIF\0\0\x20\0AV01");
                // The size is in the video itself. Pictures are numbered at 25 per second.
                ivf.extend_from_slice(&[0; 4]);
                ivf.extend_from_slice(&25u32.to_le_bytes());
                ivf.extend_from_slice(&1u32.to_le_bytes());
                ivf.extend_from_slice(&[0; 8]);
                0
            }
            None => return,
        };
        ivf.extend_from_slice(&(picture.len() as u32).to_le_bytes());
        ivf.extend_from_slice(&number.to_le_bytes());
        ivf.extend_from_slice(&picture);
        self.pictures = Some(number + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PID: u16 = 0x100;
    /// Temporal delimiter, sequence header and a frame; then a frame without sequence header.
    /// Both frames hold bytes that look like a start code.
    fn pictures() -> [Vec<Vec<u8>>; 2] {
        let frame = |fill: u8| [vec![0x32, 0xAC, 0x02, 0, 0, 1, 0, 0, 3], vec![fill; 294]].concat();
        [vec![vec![0x12, 0], vec![0x0A, 3, 1, 0, 0], frame(0x55)], vec![vec![0x12, 0], frame(0x66)]]
    }

    fn escaped(obu: &[u8]) -> Vec<u8> {
        let (mut out, mut zeros) = (START_CODE.to_vec(), 0);
        for &b in obu {
            if zeros == 2 && b <= 3 {
                out.push(3);
                zeros = 0;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            out.push(b);
        }
        out
    }

    /// TS packets of one PES packet, with or without its length.
    fn pes(payload: &[u8], with_length: bool, counter: &mut u8) -> Vec<u8> {
        let length = if with_length { payload.len() as u16 + 3 } else { 0 };
        let mut pes = vec![0, 0, 1, 0xBD, (length >> 8) as u8, length as u8, 0x80, 0, 0];
        pes.extend_from_slice(payload);
        let mut ts = Vec::new();
        for (i, part) in pes.chunks(184).enumerate() {
            let stuffing = 184 - part.len();
            let first = if i == 0 { 0x40 } else { 0 };
            ts.extend([0x47, first | (PID >> 8) as u8, PID as u8, if stuffing > 0 { 0x30 } else { 0x10 } | *counter]);
            if stuffing > 0 {
                ts.push(stuffing as u8 - 1);
                ts.extend([0, 0xFF].into_iter().chain(std::iter::repeat(0xFF)).take(stuffing - 1));
            }
            ts.extend_from_slice(part);
            *counter = (*counter + 1) & 15;
        }
        ts
    }

    /// Sizes and contents of the pictures in an IVF stream.
    fn ivf_pictures(ivf: &[u8]) -> Vec<Vec<u8>> {
        assert_eq!(&ivf[..12], b"DKIF\0\0\x20\0AV01");
        let (mut at, mut out) = (32, Vec::new());
        while at < ivf.len() {
            let size = u32::from_le_bytes(ivf[at..at + 4].try_into().unwrap()) as usize;
            assert_eq!(u64::from_le_bytes(ivf[at + 4..at + 12].try_into().unwrap()), out.len() as u64);
            out.push(ivf[at + 12..at + 12 + size].to_vec());
            at += 12 + size;
        }
        out
    }

    #[test]
    fn both_packings_give_the_same_pictures() {
        let [key, delta] = pictures();
        let expected = vec![key[1..].concat(), delta[1..].concat()];
        for with_length in [false, true] {
            for start_codes in [false, true] {
                let pack = |p: &[Vec<u8>]| if start_codes { p.iter().flat_map(|o| escaped(o)).collect() } else { p.concat() };
                let mut counter = 7;
                let (mut ivf, mut demuxer) = (Vec::new(), Demuxer::new(PID));
                // It starts with the first picture that has a sequence header.
                for p in [&delta, &key, &delta, &delta] {
                    assert!(looks_like_av1(&pack(p)));
                    demuxer.push(&pes(&pack(p), with_length, &mut counter), &mut ivf);
                }
                let got = ivf_pictures(&ivf);
                // Without a length the last one waits for the next.
                assert_eq!(got.len(), if with_length { 3 } else { 2 });
                assert_eq!(got[..2], expected[..]);
            }
        }
    }

    #[test]
    fn obus_without_size_get_one() {
        let sized = [0x32, 4, 9, 8, 7, 6];
        let bare = [0x30, 9, 8, 7, 6];
        assert_eq!(unpack(&escaped(&bare)).unwrap().0, sized);
        assert_eq!(unpack(&bare), None);
    }

    #[test]
    fn damaged_pictures_are_left_out() {
        let [key, delta] = pictures();
        let mut counter = 0;
        let ts: Vec<Vec<u8>> = [&key, &delta, &key, &delta].iter().map(|p| pes(&p.concat(), true, &mut counter)).collect();
        let (mut ivf, mut demuxer) = (Vec::new(), Demuxer::new(PID));
        demuxer.push(&ts[0], &mut ivf);
        demuxer.push(&ts[1][..188], &mut ivf);
        demuxer.push(&ts[2][188..], &mut ivf);
        demuxer.push(&ts[3], &mut ivf);
        assert_eq!(ivf_pictures(&ivf).len(), 2);
    }

    #[test]
    fn other_private_data_is_not_av1() {
        // Teletext, DVB subtitles, AC-3, DTS, Opus, KLV, AAC-LATM, H.264.
        for other in [
            &[0x10, 0x02, 0x2C, 0xFF][..], &[0x20, 0x00, 0x0F, 0x10], &[0x0B, 0x77, 0x12, 0x34], &[0x7F, 0xFE, 0x80, 0x01],
            &[0x7F, 0xE0, 0x40, 0x00], &[0x06, 0x0E, 0x2B, 0x34], &[0x56, 0xE0, 0x20, 0x00], &[0, 0, 1, 0x09, 0xF0], &[0, 0, 1, 0x67, 0x64], &[],
        ] {
            assert!(!looks_like_av1(other), "{other:02x?}");
        }
    }
}
