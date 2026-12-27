//! Measures how much of the asked sample rate a Pluto/LibreSDR really delivers over its link:
//! `cargo run --release --example iio_rate -- ip:192.168.2.1 [MS/s ...]`
//! Receives only; the transmitter is not touched.

use std::time::Instant;

use num_complex::Complex;
use qoda::iio::IioRadio;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let uri = args.first().ok_or("usage: iio_rate <uri> [MS/s ...]")?;
    let mut rates: Vec<f64> = args[1..].iter().filter_map(|a| a.parse().ok()).collect();
    if rates.is_empty() {
        rates = vec![4.0, 8.0, 10.0, 12.0];
    }
    let mut radio = IioRadio::open(uri)?;
    radio.set_frequency(745.25e6)?;
    radio.set_gain(Some(38.0))?;
    let mut buf = vec![Complex::default(); 65_536];
    for ms in rates {
        radio.set_sample_rate(ms * 1e6)?;
        // Let the blocks queued at the old rate pass.
        let settle = Instant::now();
        while settle.elapsed().as_secs_f64() < 1.0 {
            radio.read(&mut buf)?;
        }
        let (start, mut n) = (Instant::now(), 0usize);
        while start.elapsed().as_secs_f64() < 6.0 {
            n += radio.read(&mut buf)?;
        }
        let got = n as f64 / start.elapsed().as_secs_f64() / 1e6;
        println!("{ms:>5} MS/s asked, {got:.3} MS/s delivered ({:.1}%)", 100.0 * got / ms);
    }
    Ok(())
}
