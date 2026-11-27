//! Probe C (docs/RUST.md stage 0), the Rust half: decode each track as `analysis.load_audio` does (`_av_decode`
//! with PyAV, then `mono_mix`, `resample_medium` to 44.1 kHz and `resample_linear` to 16 kHz), with ffmpeg-next
//! linked against the same FFmpeg 8.1.2 dylibs that PyAV 18.1 bundles, and compare with what dump.py saved.
//!
//!     ffmpeg-probe <dump dir>
//!
//! Each step copies one in `_av_decode`, in the same order of FFmpeg calls:
//! - the stream's decoder as PyAV opens it (`avcodec_find_decoder`, the stream's parameters, `pkt_timebase`),
//!   except MP3, which gets a fresh fixed-point "mp3" decoder with only the rate and layout set;
//! - `flags2=+skip_manual` for AAC and Opus, frame and slice threads with an automatic count;
//! - PyAV's demux: every packet of the stream, a read error is an error, then one empty packet to drain;
//! - PyAV's decode: a send error of invalid data skips the packet, as does a receive error with no frame yet;
//!   a receive error after some frames keeps them;
//! - u8 and s64 samples, and more than 2 channels, go through the filter graph PyAV's AudioResampler builds
//!   (abuffer, aformat to flt at the same rate, abuffersink; FFmpeg inserts the aresample);
//! - s16 and s32 times 2^-15 and 2^-31 in float32, the first two channels kept, a mono file left only;
//! - Opus cut to the total of its packets' durations.
use std::ffi::CStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use ffmpeg_next as ff;
use ff::ffi;
use ff::format::sample::Sample;

struct Decoded {
    stereo: Vec<f32>, // interleaved L, R
    sr: u32,
    nch: usize,
    skipped: usize, // packets dropped as invalid data
}

fn err<E: std::fmt::Display>(what: &str) -> impl FnOnce(E) -> String + '_ {
    move |e| format!("{what}: {e}")
}

/// `frame.layout.name` in PyAV.
fn layout_name(l: &ffi::AVChannelLayout) -> String {
    let mut buf = [0 as std::ffi::c_char; 256];
    unsafe {
        ffi::av_channel_layout_describe(l, buf.as_mut_ptr(), buf.len());
        CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
    }
}

/// PyAV's AudioResampler(format="flt", layout=..., rate=sr), set up from its first frame.
fn resampler(f: &ff::frame::Audio, sr: u32, layout: &str, tb: ff::Rational) -> Result<ff::filter::Graph, String> {
    let fmt = unsafe { CStr::from_ptr(ffi::av_get_sample_fmt_name(f.format().into())) }.to_string_lossy().into_owned();
    let in_layout = layout_name(unsafe { &(*f.as_ptr()).ch_layout });
    let mut g = ff::filter::Graph::new();
    let args = format!("sample_rate={}:sample_fmt={fmt}:channel_layout={in_layout}:time_base={}/{}", f.rate(),
                       tb.numerator(), tb.denominator());
    g.add(&ff::filter::find("abuffer").ok_or("no abuffer")?, "in", &args).map_err(err("abuffer"))?;
    g.add(&ff::filter::find("abuffersink").ok_or("no abuffersink")?, "out", "").map_err(err("abuffersink"))?;
    let spec = format!("aformat=sample_rates={sr}:sample_fmts=flt:channel_layouts={layout}");
    g.output("in", 0).and_then(|p| p.input("out", 0)).and_then(|p| p.parse(&spec)).map_err(err("aformat"))?;
    g.validate().map_err(err("graph"))?;
    Ok(g)
}

/// `add` in `_av_decode`: the frame's first two channels as float32, appended to `out`.
fn add(out: &mut Vec<f32>, f: &ff::frame::Audio) -> Result<(), String> {
    let n = f.samples();
    let k = unsafe { (*f.as_ptr()).ch_layout.nb_channels } as usize;
    let planar = f.is_planar();
    let base = out.len();
    out.resize(base + 2 * n, 0.0);
    let o = &mut out[base..];
    let fmt = f.format();
    for c in 0..k.min(2) {
        let (plane, start, step) = if planar { (c, 0, 1) } else { (0, c, k) };
        let p = unsafe { *(*f.as_ptr()).extended_data.add(plane) };
        macro_rules! fill {
            ($t:ty, $conv:expr) => {{
                let s = unsafe { std::slice::from_raw_parts(p as *const $t, if planar { n } else { n * k }) };
                for j in 0..n {
                    o[2 * j + c] = $conv(s[start + j * step]);
                }
            }};
        }
        match fmt {
            Sample::I16(_) => fill!(i16, |x: i16| x as f32 * (1.0f32 / 32768.0)),
            Sample::I32(_) => fill!(i32, |x: i32| x as f32 * (1.0f32 / 2147483648.0)),
            Sample::F32(_) => fill!(f32, |x: f32| x),
            Sample::F64(_) => fill!(f64, |x: f64| x as f32),
            other => return Err(format!("unexpected sample format {other:?}")),
        }
    }
    Ok(())
}

enum Got {
    Frames(Vec<ff::frame::Audio>),
    Skip,
}

/// PyAV's `CodecContext.decode(packet)` and `_av_decode`'s `except InvalidDataError: continue`.
fn decode_packet(dec: &mut ff::decoder::Audio, pkt: Option<&ff::Packet>) -> Result<Got, String> {
    let sent = match pkt {
        Some(p) => dec.send_packet(p),
        None => dec.send_eof(),
    };
    match sent {
        Ok(()) => {}
        Err(ff::Error::InvalidData) => return Ok(Got::Skip),
        Err(e) => return Err(format!("avcodec_send_packet: {e}")),
    }
    let mut out = Vec::new();
    loop {
        let mut f = ff::frame::Audio::empty();
        match dec.receive_frame(&mut f) {
            Ok(()) => out.push(f),
            Err(ff::Error::Eof) => break,
            Err(ff::Error::Other { errno }) if errno == ffi::EAGAIN => break,
            Err(ff::Error::InvalidData) if !out.is_empty() => break,
            Err(ff::Error::InvalidData) => return Ok(Got::Skip),
            Err(e) => return Err(format!("avcodec_receive_frame: {e}")),
        }
    }
    Ok(Got::Frames(out))
}

fn decode(path: &Path) -> Result<Decoded, String> {
    let mut ictx = ff::format::input(path).map_err(err("open"))?;
    let (idx, tb, par) = {
        let st = ictx.streams().find(|s| s.parameters().medium() == ff::media::Type::Audio).ok_or("no audio stream")?;
        (st.index(), st.time_base(), unsafe { (*st.as_ptr()).codecpar })
    };
    let (id, nch) = unsafe { ((*par).codec_id, (*par).ch_layout.nb_channels as usize) };
    let stream_codec = ff::codec::decoder::find(id.into()).ok_or("no decoder")?;
    let name = stream_codec.name().to_string();
    let (codec, mut ctx) = if name == "mp3" || name == "mp3float" {
        // PROBE_FLOAT_MP3=1 decodes with the float decoder instead: a deliberate difference, to see the check fail
        let mp3 = if std::env::var_os("PROBE_FLOAT_MP3").is_some() { "mp3float" } else { "mp3" };
        let codec = ff::codec::decoder::find_by_name(mp3).ok_or("no mp3 decoder")?;
        let mut ctx = ff::codec::Context::new_with_codec(codec);
        unsafe {
            let p = ctx.as_mut_ptr();
            (*p).sample_rate = (*par).sample_rate;
            if ffi::av_channel_layout_copy(&mut (*p).ch_layout, &(*par).ch_layout) < 0 {
                return Err("layout".into());
            }
        }
        (codec, ctx)
    } else {
        let mut ctx = ff::codec::Context::new_with_codec(stream_codec);
        unsafe {
            let p = ctx.as_mut_ptr();
            if ffi::avcodec_parameters_to_context(p, par) < 0 {
                return Err("parameters".into());
            }
            (*p).pkt_timebase = tb.into();
        }
        (stream_codec, ctx)
    };
    unsafe {
        let p = ctx.as_mut_ptr();
        (*p).thread_count = 0;
        (*p).thread_type = ffi::FF_THREAD_FRAME | ffi::FF_THREAD_SLICE;
    }
    let sr = unsafe { (*ctx.as_ptr()).sample_rate } as u32;
    let mut opts = ff::Dictionary::new();
    if name == "aac" || name == "opus" {
        opts.set("flags2", "+skip_manual");
    }
    let mut dec = ctx.decoder().open_as_with(codec, opts).map_err(err("avcodec_open2"))?.audio().map_err(err("audio"))?;

    let mut out: Vec<f32> = Vec::new();
    let mut conv: Option<ff::filter::Graph> = None;
    let mut packets: i64 = 0;
    let mut skipped = 0;
    let pull = |g: &mut ff::filter::Graph, out: &mut Vec<f32>| -> Result<(), String> {
        loop {
            let mut f = ff::frame::Audio::empty();
            match g.get("out").unwrap().sink().frame(&mut f) {
                Ok(()) => add(out, &f)?,
                Err(ff::Error::Eof) => return Ok(()),
                Err(ff::Error::Other { errno }) if errno == ffi::EAGAIN => return Ok(()),
                Err(e) => return Err(format!("buffersink: {e}")),
            }
        }
    };
    let mut eof = false;
    while !eof {
        let mut pkt = ff::Packet::empty();
        let got = match pkt.read(&mut ictx) {
            Ok(()) if pkt.stream() != idx => continue,
            Ok(()) => {
                let d = pkt.duration();
                packets += if d == ffi::AV_NOPTS_VALUE { 0 } else { d };
                decode_packet(&mut dec, Some(&pkt))?
            }
            Err(ff::Error::Eof) => {
                eof = true;
                decode_packet(&mut dec, None)? // PyAV's flush packet at the end of demux
            }
            Err(e) => return Err(format!("av_read_frame: {e}")),
        };
        let Got::Frames(frames) = got else {
            skipped += 1;
            continue;
        };
        for f in frames {
            let plain = matches!(f.format(), Sample::I16(_) | Sample::I32(_) | Sample::F32(_) | Sample::F64(_));
            if conv.is_none() && (nch > 2 || !plain) {
                let layout = if nch > 2 { "stereo".to_string() } else { layout_name(unsafe { &(*f.as_ptr()).ch_layout }) };
                conv = Some(resampler(&f, sr, &layout, tb)?);
            }
            match conv.as_mut() {
                Some(g) => {
                    g.get("in").unwrap().source().add(&f).map_err(err("buffersrc"))?;
                    pull(g, &mut out)?;
                }
                None => add(&mut out, &f)?,
            }
        }
    }
    if let Some(g) = conv.as_mut() {
        g.get("in").unwrap().source().flush().map_err(err("buffersrc flush"))?;
        pull(g, &mut out)?;
    }
    if name == "opus" {
        let pos = (out.len() as i64 / 2).min(packets.max(0)) as usize;
        out.truncate(2 * pos);
    }
    Ok(Decoded { stereo: out, sr, nch: nch.min(2), skipped })
}

/// mono_mix, then resample_medium (unless 44.1 kHz already) and resample_linear, as load_audio does.
fn mono_and_rates(d: &Decoded) -> Result<(Vec<f32>, Vec<f32>, Vec<f32>), String> {
    let mono: Vec<f32> = if d.nch == 1 {
        d.stereo.chunks_exact(2).map(|s| s[0]).collect()
    } else {
        d.stereo.chunks_exact(2).map(|s| (s[0] + s[1]) * 0.5f32).collect()
    };
    let sr = d.sr as f64;
    let mono44 = if d.sr == 44100 {
        mono.clone()
    } else {
        let mut o = vec![0f32; dsp::resample::max_output_len(mono.len(), sr, 44100.0)];
        let n = dsp::resample::sinc_medium(&mono, &mut o, sr, 44100.0, dsp::resample::Fused { icoeff: false, acc: false })?;
        o.truncate(n);
        o
    };
    let mut o = vec![0f32; dsp::resample::max_output_len(mono.len(), sr, 16000.0)];
    let n = dsp::resample::linear(&mono, &mut o, sr, 16000.0, true)?;
    o.truncate(n);
    Ok((mono, mono44, o))
}

/// "identical", or where and how much the float32 arrays differ.
fn compare(name: &str, want: &[u8], got: &[f32]) -> (bool, String) {
    let w: Vec<f32> = want.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
    let same = w.len() == got.len() && w.iter().zip(got).all(|(a, b)| a.to_bits() == b.to_bits());
    if same {
        return (true, String::new());
    }
    let n = w.len().min(got.len());
    let diff: Vec<usize> = (0..n).filter(|&i| w[i].to_bits() != got[i].to_bits()).collect();
    let max = diff.iter().map(|&i| (w[i] - got[i]).abs()).fold(0f32, f32::max);
    (false, format!("{name}: len {} vs {} (Python vs Rust), {} of {n} differ, first at {:?}, max |diff| {max:e}",
                    w.len(), got.len(), diff.len(), diff.first()))
}

fn main() -> Result<(), String> {
    let dump = PathBuf::from(std::env::args().nth(1).ok_or("usage: ffmpeg-probe <dump dir>")?);
    ff::init().map_err(err("init"))?;
    unsafe { ffi::av_log_set_level(ffi::AV_LOG_QUIET) };
    let ver = unsafe { CStr::from_ptr(ffi::av_version_info()) }.to_string_lossy().into_owned();
    println!("FFmpeg {ver}, libavcodec {}", unsafe { ffi::avcodec_version() } >> 16);
    let mut dirs: Vec<PathBuf> = fs::read_dir(&dump).map_err(err("dump"))?.filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("meta").exists()).collect();
    dirs.sort();
    let (mut ok, mut total, mut rust_dec, mut rust_all, mut py_dec, mut py_all, mut audio) = (0, 0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for d in &dirs {
        let track = PathBuf::from(fs::read_to_string(d.join("track")).map_err(err("track"))?.trim_end());
        let meta = fs::read_to_string(d.join("meta")).map_err(err("meta"))?;
        let m: Vec<&str> = meta.split_whitespace().collect(); // sr nch decode_seconds load_seconds
        let label = format!("{} {}", d.file_name().unwrap().to_string_lossy(), track.file_name().unwrap().to_string_lossy());
        total += 1;
        if m[0] == "error" {
            match decode(&track) {
                Err(e) => { ok += 1; println!("{label}: both fail (Python: {}; Rust: {e})", m[1..].join(" ")); }
                Ok(_) => println!("{label}: DIFFERENT: Python failed ({}), Rust decoded it", m[1..].join(" ")),
            }
            continue;
        }
        let t = Instant::now();
        let dec = match decode(&track) {
            Ok(x) => x,
            Err(e) => { println!("{label}: DIFFERENT: Rust failed: {e}"); continue; }
        };
        let td = t.elapsed().as_secs_f64();
        let (_, mono44, mono16) = mono_and_rates(&dec)?;
        let tall = t.elapsed().as_secs_f64();
        let mut notes = Vec::new();
        if dec.sr.to_string() != m[0] || dec.nch.to_string() != m[1] {
            notes.push(format!("rate/channels {} {} vs {} {}", m[0], m[1], dec.sr, dec.nch));
        }
        for (name, got) in [("stereo", &dec.stereo), ("mono44", &mono44), ("mono16", &mono16)] {
            let want = fs::read(d.join(format!("{name}.bin"))).map_err(err(name))?;
            let (same, why) = compare(name, &want, got);
            if !same {
                notes.push(why);
            }
        }
        let (pd, pa): (f64, f64) = (m[2].parse().unwrap(), m[3].parse().unwrap());
        let secs = dec.stereo.len() as f64 / 2.0 / dec.sr as f64;
        audio += secs;
        rust_dec += td;
        rust_all += tall;
        py_dec += pd;
        py_all += pa;
        let verdict = if notes.is_empty() { ok += 1; "identical".to_string() } else { format!("DIFFERENT: {}", notes.join("; ")) };
        let skip = if dec.skipped > 0 { format!(", {} damaged packets skipped", dec.skipped) } else { String::new() };
        println!("{label}: {} Hz, {} ch, {secs:.0} s{skip}: {verdict}. decode Rust {td:.2} s / Python {pd:.2} s, \
                  load_audio Rust {tall:.2} s / Python {pa:.2} s", dec.sr, dec.nch);
    }
    let n = total.max(1) as f64;
    println!("\n{ok} of {total} identical. Per track ({:.1} min of audio on average): decode Rust {:.2} s, Python {:.2} s; \
              load_audio Rust {:.2} s, Python {:.2} s", audio / n / 60.0, rust_dec / n, py_dec / n, rust_all / n, py_all / n);
    if ok == total { Ok(()) } else { Err(format!("{} of {total} differ", total - ok)) }
}
