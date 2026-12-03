//! The gate's way into the crate (dsp/check_demucs.py), raw little-endian float32, channel after channel:
//!   demucs-probe stems MODEL IN SR OUT [cpu|coreml|auto]   IN: 2 channels at SR; OUT: 4 stems x 2 channels at 44.1k
//!   demucs-probe resample IN OLD_SR NEW_SR OUT             IN/OUT: one channel
//! Prints the device and the seconds taken on stderr.

use std::path::Path;
use std::time::Instant;

fn read(p: &str) -> Vec<f32> {
    std::fs::read(p).expect("read").as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
}

fn write(p: &str, v: impl IntoIterator<Item = f32>) {
    let bytes: Vec<u8> = v.into_iter().flat_map(f32::to_le_bytes).collect();
    std::fs::write(p, bytes).expect("write");
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let t0 = Instant::now();
    match a[0].as_str() {
        "resample" => {
            let r = demucs::resample::ResampleFrac::new(a[2].parse().unwrap(), a[3].parse().unwrap());
            write(&a[4], r.apply(&read(&a[1])));
        }
        "stems" => {
            let dev = match a.get(5).map(String::as_str) {
                Some("cpu") => demucs::Device::Cpu,
                Some("coreml") => demucs::Device::CoreMl,
                _ => demucs::Device::Auto,
            };
            let sep = demucs::Separator::open(Path::new(&a[1]), dev).unwrap_or_else(|e| panic!("{e}"));
            let t1 = Instant::now();
            let x = read(&a[2]);
            let n = x.len() / 2;
            let x = [x[..n].to_vec(), x[n..].to_vec()];
            let st = sep.stems(&x, a[3].parse().unwrap(), &|| false).unwrap_or_else(|e| panic!("{e}"));
            write(&a[4], st.into_iter().flat_map(|s| s.into_iter().flatten()));
            eprintln!("device {} load {:.1}s", sep.device, (t1 - t0).as_secs_f64());
        }
        c => panic!("unknown {c}"),
    }
    eprintln!("took {:.2}s", t0.elapsed().as_secs_f64());
}
