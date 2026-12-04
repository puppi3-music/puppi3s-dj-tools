//! Decoding audio files with FFmpeg, bit for bit as the Python app does it with PyAV 18.1 on the same FFmpeg
//! build (docs/RUST.md stage 1; checked by `dsp/check.py --steps decode` and its `--stems`).
//!
//! [`decode`] is `analysis._av_decode`, which gives Essentia's AudioLoader output from current FFmpeg. It repeats
//! the FFmpeg calls PyAV makes, in the same order:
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
//!
//! [`decode_stems`] is `standalone.decode_stems`: streams 1 to 4 of a stem file, each through its own
//! AudioResampler to mono float at one rate, read in one pass; any decode error is an error, as there.
use std::ffi::CStr;
use std::path::Path;
use std::sync::Once;

use ffmpeg_next as ff;
use ff::ffi;
use ff::format::sample::Sample;

/// A decoded file, as `_av_decode` returns it.
pub struct Decoded {
    /// Interleaved left, right at the file's own rate. A mono file has a silent right channel.
    pub stereo: Vec<f32>,
    pub sample_rate: u32,
    /// The file's channel count, at most 2.
    pub channels: usize,
    /// Packets skipped as damaged (invalid data).
    pub skipped: usize,
}

/// Why a file couldn't be read: `NotFound` when the file isn't there (FileNotFoundError on the Python side).
#[derive(Debug)]
pub enum Error {
    NotFound(String),
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotFound(s) | Error::Other(s) => f.write_str(s),
        }
    }
}

type Result<T> = std::result::Result<T, Error>;

fn err<E: std::fmt::Display>(what: &str) -> impl FnOnce(E) -> Error + '_ {
    move |e| Error::Other(format!("{what}: {e}"))
}

fn other(s: &str) -> Error {
    Error::Other(s.to_string())
}

static INIT: Once = Once::new();

/// FFmpeg set up once, its log quiet (PyAV's default too).
fn init() {
    INIT.call_once(|| {
        let _ = ff::init();
        unsafe { ffi::av_log_set_level(ffi::AV_LOG_QUIET) };
    });
}

/// The FFmpeg version linked, e.g. "8.1.2".
pub fn ffmpeg_version() -> String {
    init();
    unsafe { CStr::from_ptr(ffi::av_version_info()) }.to_string_lossy().into_owned()
}

/// `frame.layout.name` in PyAV.
fn layout_name(l: &ffi::AVChannelLayout) -> String {
    let mut buf = [0 as std::ffi::c_char; 256];
    unsafe {
        ffi::av_channel_layout_describe(l, buf.as_mut_ptr(), buf.len());
        CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
    }
}

fn frame_layout(f: &ff::frame::Audio) -> &ffi::AVChannelLayout {
    unsafe { &(*f.as_ptr()).ch_layout }
}

/// PyAV's AudioResampler(format="flt", layout=..., rate=...): passthrough when the first frame already has that
/// format, layout and rate; otherwise abuffer -> aformat -> abuffersink, set up from the first frame.
struct Resampler {
    layout: String,
    rate: u32,
    graph: Option<ff::filter::Graph>,
    passthrough: bool,
    template: Option<(i32, String, u32)>, // the first frame's sample format, layout and rate
}

impl Resampler {
    fn new(layout: &str, rate: u32) -> Self {
        Resampler { layout: layout.to_string(), rate, graph: None, passthrough: false, template: None }
    }

    /// `resample(frame)`, or `resample(None)` to flush; each frame out goes to `put`.
    fn resample(&mut self, f: Option<&ff::frame::Audio>, tb: ff::Rational,
                put: &mut dyn FnMut(&ff::frame::Audio) -> Result<()>) -> Result<()> {
        if self.graph.is_none() && f.is_none() {
            return Ok(());
        }
        if self.passthrough {
            return f.map_or(Ok(()), put);
        }
        if self.graph.is_none() {
            let f = f.unwrap();
            let fmt: ffi::AVSampleFormat = f.format().into();
            let in_layout = layout_name(frame_layout(f));
            self.template = Some((fmt as i32, in_layout.clone(), f.rate()));
            let mut want = unsafe { std::mem::zeroed::<ffi::AVChannelLayout>() };
            let name = std::ffi::CString::new(self.layout.as_str()).unwrap();
            let same_layout = unsafe {
                let ok = ffi::av_channel_layout_from_string(&mut want, name.as_ptr()) == 0
                    && ffi::av_channel_layout_compare(frame_layout(f), &want) == 0;
                ffi::av_channel_layout_uninit(&mut want);
                ok
            };
            if fmt == ffi::AVSampleFormat::AV_SAMPLE_FMT_FLT && same_layout && f.rate() == self.rate {
                self.passthrough = true;
                return put(f);
            }
            let fmt_name = unsafe { CStr::from_ptr(ffi::av_get_sample_fmt_name(fmt)) }.to_string_lossy().into_owned();
            let mut g = ff::filter::Graph::new();
            let args = format!("sample_rate={}:sample_fmt={fmt_name}:channel_layout={in_layout}:time_base={}/{}",
                               f.rate(), tb.numerator(), tb.denominator());
            g.add(&ff::filter::find("abuffer").ok_or(other("no abuffer"))?, "in", &args).map_err(err("abuffer"))?;
            g.add(&ff::filter::find("abuffersink").ok_or(other("no abuffersink"))?, "out", "")
                .map_err(err("abuffersink"))?;
            let spec = format!("aformat=sample_rates={}:sample_fmts=flt:channel_layouts={}", self.rate, self.layout);
            g.output("in", 0).and_then(|p| p.input("out", 0)).and_then(|p| p.parse(&spec)).map_err(err("aformat"))?;
            g.validate().map_err(err("graph"))?;
            self.graph = Some(g);
        }
        let g = self.graph.as_mut().unwrap();
        match f {
            Some(f) => {
                let (fmt, layout, rate) = self.template.as_ref().unwrap();
                let ff_fmt: ffi::AVSampleFormat = f.format().into();
                if ff_fmt as i32 != *fmt || layout_name(frame_layout(f)) != *layout || f.rate() != *rate {
                    return Err(other("Frame does not match AudioResampler setup."));
                }
                g.get("in").unwrap().source().add(f).map_err(err("buffersrc"))?;
            }
            None => g.get("in").unwrap().source().flush().map_err(err("buffersrc flush"))?,
        }
        loop {
            let mut o = ff::frame::Audio::empty();
            match g.get("out").unwrap().sink().frame(&mut o) {
                Ok(()) => put(&o)?,
                Err(ff::Error::Eof) => return Ok(()),
                Err(ff::Error::Other { errno }) if errno == ffi::EAGAIN => return Ok(()),
                Err(e) => return Err(Error::Other(format!("buffersink: {e}"))),
            }
        }
    }
}

/// `add` in `_av_decode`: the frame's first two channels as float32, appended to interleaved `out`.
fn add_stereo(out: &mut Vec<f32>, f: &ff::frame::Audio) -> Result<()> {
    let n = f.samples();
    let k = frame_layout(f).nb_channels as usize;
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
            other_fmt => return Err(Error::Other(format!("unexpected sample format {other_fmt:?}"))),
        }
    }
    Ok(())
}

/// A packed float mono frame (the stem resamplers' output) appended to `out`.
fn add_mono(out: &mut Vec<f32>, f: &ff::frame::Audio) -> Result<()> {
    if !matches!(f.format(), Sample::F32(_)) || frame_layout(f).nb_channels != 1 {
        return Err(other("expected mono float frames"));
    }
    let p = unsafe { *(*f.as_ptr()).extended_data };
    out.extend_from_slice(unsafe { std::slice::from_raw_parts(p as *const f32, f.samples()) });
    Ok(())
}

enum Got {
    Frames(Vec<ff::frame::Audio>),
    Invalid,
}

/// PyAV's `CodecContext.decode(packet)` (None: its empty flush packet). `Invalid` where PyAV raises
/// InvalidDataError.
fn decode_packet(dec: &mut ff::decoder::Audio, pkt: Option<&ff::Packet>) -> Result<Got> {
    let sent = match pkt {
        Some(p) => dec.send_packet(p),
        None => dec.send_eof(),
    };
    match sent {
        Ok(()) => {}
        Err(ff::Error::InvalidData) => return Ok(Got::Invalid),
        Err(e) => return Err(Error::Other(format!("avcodec_send_packet: {e}"))),
    }
    let mut out = Vec::new();
    loop {
        let mut f = ff::frame::Audio::empty();
        match dec.receive_frame(&mut f) {
            Ok(()) => out.push(f),
            Err(ff::Error::Eof) => break,
            Err(ff::Error::Other { errno }) if errno == ffi::EAGAIN => break,
            Err(ff::Error::InvalidData) if !out.is_empty() => break,
            Err(ff::Error::InvalidData) => return Ok(Got::Invalid),
            Err(e) => return Err(Error::Other(format!("avcodec_receive_frame: {e}"))),
        }
    }
    Ok(Got::Frames(out))
}

fn open_input(path: &Path) -> Result<ff::format::context::Input> {
    init();
    ff::format::input(path).map_err(|e| match e {
        ff::Error::Other { errno } if errno == ffi::ENOENT => Error::NotFound(format!("No such file: {}", path.display())),
        e => Error::Other(format!("can't open {}: {e}", path.display())),
    })
}

/// The stream's decoder as PyAV's `stream.codec_context` opens it (its parameters and `pkt_timebase`), with
/// `thread_type` and options set before it opens.
fn stream_decoder(st: &ff::format::stream::Stream, thread_type: i32, opts: ff::Dictionary)
    -> Result<ff::decoder::Audio> {
    let par = unsafe { (*st.as_ptr()).codecpar };
    let codec = ff::codec::decoder::find(unsafe { (*par).codec_id }.into()).ok_or(other("no decoder"))?;
    let mut ctx = ff::codec::Context::new_with_codec(codec);
    unsafe {
        let p = ctx.as_mut_ptr();
        if ffi::avcodec_parameters_to_context(p, par) < 0 {
            return Err(other("avcodec_parameters_to_context"));
        }
        (*p).pkt_timebase = st.time_base().into();
        (*p).thread_count = 0;
        (*p).thread_type = thread_type;
    }
    ctx.decoder().open_as_with(codec, opts).map_err(err("avcodec_open2"))?.audio().map_err(err("audio"))
}

/// `analysis._av_decode`: the file's first audio stream as stereo float32 at its own rate.
pub fn decode(path: &Path) -> Result<Decoded> {
    let mut ictx = open_input(path)?;
    let st = ictx.streams().find(|s| s.parameters().medium() == ff::media::Type::Audio)
        .ok_or(other("no audio stream"))?;
    let (idx, tb) = (st.index(), st.time_base());
    let par = unsafe { (*st.as_ptr()).codecpar };
    let (id, nch) = unsafe { ((*par).codec_id, (*par).ch_layout.nb_channels as usize) };
    let name = ff::codec::decoder::find(id.into()).ok_or(other("no decoder"))?.name().to_string();
    let threads = ffi::FF_THREAD_FRAME | ffi::FF_THREAD_SLICE; // cc.thread_type = "AUTO"
    let mut opts = ff::Dictionary::new();
    if name == "aac" || name == "opus" {
        opts.set("flags2", "+skip_manual");
    }
    let mut dec = if name == "mp3" || name == "mp3float" {
        // av.CodecContext.create("mp3", "r") with the stream's rate and layout: the fixed-point decoder
        let codec = ff::codec::decoder::find_by_name("mp3").ok_or(other("no mp3 decoder"))?;
        let mut ctx = ff::codec::Context::new_with_codec(codec);
        unsafe {
            let p = ctx.as_mut_ptr();
            (*p).sample_rate = (*par).sample_rate;
            if ffi::av_channel_layout_copy(&mut (*p).ch_layout, &(*par).ch_layout) < 0 {
                return Err(other("av_channel_layout_copy"));
            }
            (*p).thread_count = 0;
            (*p).thread_type = threads;
        }
        ctx.decoder().open_as_with(codec, opts).map_err(err("avcodec_open2"))?.audio().map_err(err("audio"))?
    } else {
        stream_decoder(&st, threads, opts)?
    };
    let sr = unsafe { (*par).sample_rate } as u32; // cc.sample_rate, read before it opens

    let mut out: Vec<f32> = Vec::new();
    let mut conv: Option<Resampler> = None;
    let mut packets: i64 = 0;
    let mut skipped = 0;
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
                decode_packet(&mut dec, None)?
            }
            Err(e) => return Err(Error::Other(format!("av_read_frame: {e}"))),
        };
        let Got::Frames(frames) = got else {
            skipped += 1; // except av.error.InvalidDataError: continue
            continue;
        };
        for f in frames {
            let plain = matches!(f.format(), Sample::I16(_) | Sample::I32(_) | Sample::F32(_) | Sample::F64(_));
            if conv.is_none() && (nch > 2 || !plain) {
                let layout = if nch > 2 { "stereo".to_string() } else { layout_name(frame_layout(&f)) };
                conv = Some(Resampler::new(&layout, sr));
            }
            match conv.as_mut() {
                Some(r) => r.resample(Some(&f), tb, &mut |g| add_stereo(&mut out, g))?,
                None => add_stereo(&mut out, &f)?,
            }
        }
    }
    if let Some(r) = conv.as_mut() {
        r.resample(None, tb, &mut |g| add_stereo(&mut out, g))?;
    }
    if name == "opus" {
        let pos = (out.len() as i64 / 2).min(packets) as usize;
        out.truncate(2 * pos);
    }
    out.shrink_to_fit();
    Ok(Decoded { stereo: out, sample_rate: sr, channels: nch.min(2), skipped })
}

/// `standalone.decode_stems`: audio streams 1 to 4 of a stem file (drums, bass, other, vocals) as mono float32
/// at `rate`, read in one pass. None when the file has fewer than 5 audio streams.
pub fn decode_stems(path: &Path, rate: u32) -> Result<Option<Vec<Vec<f32>>>> {
    let mut ictx = open_input(path)?;
    let streams: Vec<_> = ictx.streams().filter(|s| s.parameters().medium() == ff::media::Type::Audio)
        .skip(1).take(4).collect();
    if streams.len() < 4 {
        return Ok(None);
    }
    let ids: Vec<usize> = streams.iter().map(|s| s.index()).collect();
    let tbs: Vec<ff::Rational> = streams.iter().map(|s| s.time_base()).collect();
    // PyAV's defaults: thread_count 0, thread_type SLICE, no options
    let mut decs = streams.iter().map(|s| stream_decoder(s, ffi::FF_THREAD_SLICE, ff::Dictionary::new()))
        .collect::<Result<Vec<_>>>()?;
    drop(streams);
    let mut rs: Vec<Resampler> = ids.iter().map(|_| Resampler::new("mono", rate)).collect();
    let mut out: Vec<Vec<f32>> = vec![Vec::new(); ids.len()];
    let mut run = |k: usize, pkt: Option<&ff::Packet>, decs: &mut Vec<ff::decoder::Audio>| -> Result<()> {
        let Got::Frames(frames) = decode_packet(&mut decs[k], pkt)? else {
            return Err(Error::Other(format!("invalid data in stream {}", ids[k])));
        };
        for f in frames {
            let o = &mut out[k];
            rs[k].resample(Some(&f), tbs[k], &mut |g| add_mono(o, g))?;
        }
        Ok(())
    };
    loop {
        let mut pkt = ff::Packet::empty();
        match pkt.read(&mut ictx) {
            Ok(()) => {
                if let Some(k) = ids.iter().position(|&i| i == pkt.stream()) {
                    run(k, Some(&pkt), &mut decs)?;
                }
            }
            Err(ff::Error::Eof) => break,
            Err(e) => return Err(Error::Other(format!("av_read_frame: {e}"))),
        }
    }
    for k in 0..ids.len() {
        run(k, None, &mut decs)?; // demux's flush packets, in stream order
    }
    drop(run);
    for (k, r) in rs.iter_mut().enumerate() {
        let o = &mut out[k];
        r.resample(None, tbs[k], &mut |g| add_mono(o, g))?;
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A WAV file of `frames` (interleaved, `ch` channels) in PCM format `tag` (1 int, 3 float), `bits` per sample.
    fn wav(path: &Path, data: &[u8], sr: u32, ch: u16, bits: u16, tag: u16) {
        let block = ch * bits / 8;
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(b"RIFF").unwrap();
        f.write_all(&(36 + data.len() as u32).to_le_bytes()).unwrap();
        f.write_all(b"WAVEfmt ").unwrap();
        f.write_all(&16u32.to_le_bytes()).unwrap();
        f.write_all(&tag.to_le_bytes()).unwrap();
        f.write_all(&ch.to_le_bytes()).unwrap();
        f.write_all(&sr.to_le_bytes()).unwrap();
        f.write_all(&(sr * block as u32).to_le_bytes()).unwrap();
        f.write_all(&block.to_le_bytes()).unwrap();
        f.write_all(&bits.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&(data.len() as u32).to_le_bytes()).unwrap();
        f.write_all(data).unwrap();
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("audio-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }

    #[test]
    fn s16_stereo_scaled_exactly() {
        let v: Vec<i16> = (0..2000).map(|i| ((i * 37) % 65536 - 32768) as i16).collect();
        let p = tmp("s16.wav");
        wav(&p, &v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>(), 48000, 2, 16, 1);
        let d = decode(&p).unwrap();
        assert_eq!((d.sample_rate, d.channels, d.skipped), (48000, 2, 0));
        let want: Vec<f32> = v.iter().map(|&x| x as f32 * (1.0f32 / 32768.0)).collect();
        assert_eq!(d.stereo, want);
    }

    #[test]
    fn mono_in_left_channel() {
        let v: Vec<f32> = (0..1500).map(|i| (i as f32 * 0.01).sin() * 1.3).collect();
        let p = tmp("mono-f32.wav");
        wav(&p, &v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>(), 44100, 1, 32, 3);
        let d = decode(&p).unwrap();
        assert_eq!((d.sample_rate, d.channels), (44100, 1));
        let left: Vec<f32> = d.stereo.iter().step_by(2).copied().collect();
        assert_eq!(left, v);
        assert!(d.stereo.iter().skip(1).step_by(2).all(|&x| x == 0.0));
    }

    #[test]
    fn u8_goes_through_the_resampler() {
        let v: Vec<u8> = (0..4000).map(|i| (i * 7 % 256) as u8).collect();
        let p = tmp("u8.wav");
        wav(&p, &v, 22050, 2, 8, 1);
        let d = decode(&p).unwrap();
        assert_eq!(d.stereo.len(), v.len());
        // swresample's u8 to float: (x - 128) / 128
        let want: Vec<f32> = v.iter().map(|&x| (x as f32 - 128.0) * (1.0 / 128.0)).collect();
        assert_eq!(d.stereo, want);
    }

    #[test]
    fn missing_file_is_not_found() {
        assert!(matches!(decode(Path::new("/no/such/file.flac")), Err(Error::NotFound(_))));
    }

    /// tests/test_decode.py's missing_and_unreadable: a file that isn't audio is an error, not a missing file (Python's
    /// ValueError, where a missing one is FileNotFoundError).
    #[test]
    fn junk_is_unreadable_not_missing() {
        let p = tmp("junk.mp3");
        std::fs::write(&p, b"not audio at all".repeat(10)).unwrap();
        assert!(matches!(decode(&p), Err(Error::Other(_))));
        assert!(matches!(decode_stems(&p, 44100), Err(Error::Other(_))));
    }

    #[test]
    fn plain_file_has_no_stems() {
        let p = tmp("plain.wav");
        wav(&p, &[0u8; 400], 44100, 2, 16, 1);
        assert!(decode_stems(&p, 44100).unwrap().is_none());
    }
}

/// ffprobe's time print (`ts * av_q2d(time_base)` as "%f", "N/A" without a timestamp).
fn ffprobe_time(ts: i64, tb: ff::Rational) -> String {
    if ts == ffi::AV_NOPTS_VALUE {
        return "N/A".into();
    }
    format!("{:.6}", ts as f64 * (tb.numerator() as f64 / tb.denominator() as f64))
}

/// What `traktor.audio_offset`'s ffprobe prints for the first audio stream (`-select_streams a:0`): its sample rate
/// and either its `start_time` (packet = false, the MP3 call) or the first packet's `pts_time` (packet = true, the
/// m4a call with `-read_intervals %+#1`), as ffprobe formats them. None where ffprobe prints nothing: the file
/// doesn't open, has no audio stream, or (packet) no packet.
pub fn probe_offset(path: &Path, packet: bool) -> Option<(i64, String)> {
    let mut ictx = open_input(path).ok()?;
    let st = ictx.streams().find(|s| s.parameters().medium() == ff::media::Type::Audio)?;
    let (idx, tb) = (st.index(), st.time_base());
    let sr = unsafe { (*(*st.as_ptr()).codecpar).sample_rate } as i64;
    if !packet {
        return Some((sr, ffprobe_time(st.start_time(), tb)));
    }
    for (s, pkt) in ictx.packets() {
        if s.index() == idx {
            return Some((sr, ffprobe_time(pkt.pts().unwrap_or(ffi::AV_NOPTS_VALUE), tb)));
        }
    }
    None
}
