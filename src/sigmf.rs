//! Reading SigMF recordings (cf32_le and ci16_le).

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use num_complex::Complex;

pub struct Recording {
    pub sample_rate: f64,
    /// RF centre frequency of the recording (Hz); 0 if missing from the metadata.
    pub frequency: f64,
    pub samples: Vec<Complex<f32>>,
}

/// `path` may be the `.sigmf-meta`, the `.sigmf-data` or the base name without extension.
/// If `max_samples` is given, only that many leading samples are read.
pub fn read(path: &Path, max_samples: Option<usize>) -> io::Result<Recording> {
    let Head { sample_rate, frequency, float } = read_meta(path)?;
    let bytes = std::fs::read(path.with_extension("sigmf-data"))?;
    let mut samples: Vec<Complex<f32>> = if float {
        bytes.chunks_exact(8).map(float_sample).collect()
    } else {
        bytes.chunks_exact(4).map(int_sample).collect()
    };
    if let Some(max) = max_samples {
        samples.truncate(max);
    }
    Ok(Recording { sample_rate, frequency, samples })
}

/// Reads a recording piece by piece without loading it, starting over at its end.
pub struct LoopReader {
    pub sample_rate: f64,
    /// RF centre frequency (Hz); 0 if missing from the metadata.
    pub frequency: f64,
    data: BufReader<File>,
    float: bool,
    bytes: Vec<u8>,
}

impl LoopReader {
    /// `path` as in [`read`].
    pub fn open(path: &Path) -> io::Result<Self> {
        let head = read_meta(path)?;
        let file = File::open(path.with_extension("sigmf-data"))?;
        if file.metadata()?.len() < 8 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the recording is empty"));
        }
        Ok(Self {
            sample_rate: head.sample_rate,
            frequency: head.frequency,
            data: BufReader::with_capacity(1 << 20, file),
            float: head.float,
            bytes: Vec::new(),
        })
    }

    /// Fills `out` completely.
    pub fn read(&mut self, out: &mut [Complex<f32>]) -> io::Result<()> {
        let size = if self.float { 8 } else { 4 };
        self.bytes.resize(out.len() * size, 0);
        let mut filled = 0;
        while filled < self.bytes.len() {
            let n = self.data.read(&mut self.bytes[filled..])?;
            if n == 0 {
                self.data.seek(SeekFrom::Start(0))?;
                filled -= filled % size;
            }
            filled += n;
        }
        for (z, c) in out.iter_mut().zip(self.bytes.chunks_exact(size)) {
            *z = if self.float { float_sample(c) } else { int_sample(c) };
        }
        Ok(())
    }
}

struct Head {
    sample_rate: f64,
    frequency: f64,
    float: bool,
}

fn read_meta(path: &Path) -> io::Result<Head> {
    let meta = std::fs::read_to_string(path.with_extension("sigmf-meta"))?;
    let invalid = |msg: &str| io::Error::new(io::ErrorKind::InvalidData, msg.to_string());
    let float = meta.contains("\"cf32_le\"");
    if !float && !meta.contains("\"ci16_le\"") {
        return Err(invalid("only cf32_le and ci16_le recordings are supported"));
    }
    let sample_rate = number(&meta, "core:sample_rate").ok_or_else(|| invalid("core:sample_rate is missing"))?;
    Ok(Head { sample_rate, frequency: number(&meta, "core:frequency").unwrap_or(0.0), float })
}

fn float_sample(c: &[u8]) -> Complex<f32> {
    Complex::new(f32::from_le_bytes([c[0], c[1], c[2], c[3]]), f32::from_le_bytes([c[4], c[5], c[6], c[7]]))
}

/// ci16: full scale ±32768.
fn int_sample(c: &[u8]) -> Complex<f32> {
    let part = |a, b| i16::from_le_bytes([a, b]) as f32 / 32768.0;
    Complex::new(part(c[0], c[1]), part(c[2], c[3]))
}

/// Finds the first number of the form `"key": number` in a JSON text.
/// Enough for simple metadata without needing a full JSON parser.
fn number(json: &str, key: &str) -> Option<f64> {
    let quoted = format!("\"{key}\"");
    let rest = &json[json.find(&quoted)? + quoted.len()..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_numbers_from_meta() {
        let meta = r#"{ "global": { "core:sample_rate": 2400000, "core:datatype": "cf32_le" },
            "captures": [ { "core:frequency": 10491518750.32 } ] }"#;
        assert_eq!(number(meta, "core:sample_rate"), Some(2_400_000.0));
        assert_eq!(number(meta, "core:frequency"), Some(10_491_518_750.32));
        assert_eq!(number(meta, "core:missing"), None);
    }

    #[test]
    fn loop_reader_starts_over_at_the_end() {
        let base = std::env::temp_dir().join(format!("qoda-loop-{}", std::process::id()));
        let meta = r#"{"global":{"core:datatype":"ci16_le","core:sample_rate":1000},"captures":[{"core:frequency":5}]}"#;
        std::fs::write(base.with_extension("sigmf-meta"), meta).unwrap();
        let data: Vec<u8> = (0..3i16).flat_map(|i| [(i * 8192).to_le_bytes(), 0i16.to_le_bytes()].concat()).collect();
        std::fs::write(base.with_extension("sigmf-data"), data).unwrap();
        let mut reader = LoopReader::open(&base).unwrap();
        let mut out = vec![Complex::default(); 7];
        reader.read(&mut out).unwrap();
        let re: Vec<f32> = out.iter().map(|z| z.re).collect();
        assert_eq!(re, [0.0, 0.25, 0.5, 0.0, 0.25, 0.5, 0.0]);
        let _ = std::fs::remove_file(base.with_extension("sigmf-meta"));
        let _ = std::fs::remove_file(base.with_extension("sigmf-data"));
    }
}
