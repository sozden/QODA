//! Lists the Pluto/LibreSDR receivers on USB and the local network: `cargo run --example iio_find`

fn main() -> Result<(), String> {
    for f in qoda::iio::discover(true)? {
        println!("{}  {}", f.uri, f.model);
    }
    Ok(())
}
