//! Compares transfer sizes and queue lengths of a Pluto/LibreSDR at one sample rate, in turns:
//! `cargo run --release --example iio_buffers -- ip:192.168.2.1 10 65536x16 262144x16 ...`
//! Receives only; the transmitter is not touched. No other program may use the receiver meanwhile.

use std::time::Instant;

use num_complex::Complex;
use qoda::iio::IioRadio;

const ROUNDS: usize = 3;
const SECONDS: f64 = 4.0;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [uri, rate, sizes @ ..] = args.as_slice() else {
        return Err("usage: iio_buffers <uri> <MS/s> <samples>x<queue> ...".into());
    };
    let rate = rate.parse::<f64>().map_err(|e| e.to_string())? * 1e6;
    let mut out = vec![Complex::default(); 65_536];
    for round in 1..=ROUNDS {
        for size in sizes {
            let parsed = size.split_once('x').and_then(|(s, q)| Some((s.parse().ok()?, q.parse().ok()?)));
            let (samples, queue) = parsed.ok_or(format!("{size}: not <samples>x<queue>"))?;
            let mut radio = IioRadio::open_with(uri, samples, queue)?;
            radio.set_sample_rate(rate)?;
            radio.set_gain(Some(38.0))?;
            let settle = Instant::now();
            while settle.elapsed().as_secs_f64() < 0.7 {
                radio.read(&mut out)?;
            }
            radio.take_overflow();
            let (start, mut n, mut longest) = (Instant::now(), 0usize, 0.0f64);
            while start.elapsed().as_secs_f64() < SECONDS {
                let before = Instant::now();
                n += radio.read(&mut out)?;
                longest = longest.max(before.elapsed().as_secs_f64());
            }
            let got = n as f64 / start.elapsed().as_secs_f64() / rate;
            let lost = if radio.take_overflow() { "samples lost" } else { "complete" };
            println!("{round} {size:>12}: {:.1}% delivered, {lost}, longest wait {:.0} ms", 100.0 * got, longest * 1e3);
        }
    }
    Ok(())
}
