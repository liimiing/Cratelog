//! Native spectrum. Only the PCM decoder talks to a child process. The worker
//! owns all FFT state and queues at most 200 ms of compact column heights.
use super::*;
use rustfft::{Fft, FftPlanner, num_complex::Complex32};
use std::io::{self, BufReader};
const RATE: usize = 44100;
const N: usize = 4096;
const WIDTH: usize = 1200;
const ROWS: f32 = 180.;
const HOP: usize = RATE / 60;
pub const STEP: f64 = HOP as f64 / RATE as f64;
pub type Bars = [[u8; 2]; WIDTH];

pub fn fraction(bin: f32) -> f32 {
    1. - (WIDTH as f32).powf(-bin.min((N / 2 - 1) as f32) / (N / 2 - 1) as f32)
}
pub fn hz_fraction(hz: f32) -> f32 {
    fraction(hz * N as f32 / RATE as f32)
}

struct Transform {
    fft: Arc<dyn Fft<f32>>,
    scratch: Vec<Complex32>,
    data: Vec<Complex32>,
    hann: Vec<f32>,
    norm: f32,
    ranges: Vec<std::ops::Range<usize>>,
    db: Vec<[f32; 2]>,
    first: bool,
}
impl Transform {
    fn new() -> Self {
        let fft = FftPlanner::new().plan_fft_forward(N);
        let hann: Vec<f32> = (0..N)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (N - 1) as f32).cos())
            .collect();
        let norm = hann.iter().map(|a| a * a).sum::<f32>().recip();
        let ranges = (0..N / 2)
            .map(|i| {
                let x = WIDTH as f32 * fraction(i as f32);
                let width = (WIDTH as f32 * fraction((i + 1) as f32) - x).ceil().max(1.) as usize;
                x as usize..(x as usize + width).min(WIDTH)
            })
            .collect();
        Self {
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()],
            fft,
            hann,
            norm,
            ranges,
            data: vec![Complex32::default(); N],
            db: vec![[-120.; 2]; N / 2],
            first: true,
        }
    }
    fn analyze(&mut self, pcm: &[[f32; 2]], channels: usize) -> Arc<Bars> {
        let mut bars = Arc::new([[0u8; 2]; WIDTH]);
        let columns = Arc::get_mut(&mut bars).unwrap();
        for ch in 0..channels {
            for ((z, s), w) in self.data.iter_mut().zip(pcm).zip(&self.hann) {
                *z = Complex32::new(s[ch] * w, 0.);
            }
            self.fft
                .process_with_scratch(&mut self.data, &mut self.scratch);
            for (i, range) in self.ranges.iter().enumerate() {
                let amplitude = (self.data[i].norm() * self.norm).clamp(1e-6, 1.);
                let db = 20. * amplitude.log10();
                let prev = &mut self.db[i][ch];
                // Two 60 Hz release steps equal the old 30 Hz half-life.
                let weight = if self.first {
                    1.
                } else if db > *prev {
                    0.55
                } else {
                    1. - std::f32::consts::FRAC_1_SQRT_2
                };
                *prev += weight * (db - *prev);
                if *prev <= -100. {
                    continue;
                }
                let height = (bar_fraction(*prev) * ROWS).round().max(1.) as u8;
                for col in &mut columns[range.clone()] {
                    col[ch] = col[ch].max(height);
                }
            }
        }
        self.first = false;
        bars
    }
}

// FFmpeg emits a streaming WAV header. Preserve mono instead of upmixing it
// to two attenuated channels. Ignore optional metadata before the data chunk.
fn channels(r: &mut impl Read) -> io::Result<usize> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "spectrum PCM header");
    let mut header = [0; 12];
    r.read_exact(&mut header)?;
    if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return Err(invalid());
    }
    let mut ch = None;
    for _ in 0..32 {
        let mut chunk = [0; 8];
        r.read_exact(&mut chunk)?;
        if &chunk[..4] == b"data" {
            return ch.ok_or_else(invalid);
        }
        let len = u32::from_le_bytes(chunk[4..].try_into().unwrap()) as usize;
        if len > 65536 {
            return Err(invalid());
        }
        let mut bytes = vec![0; len + (len & 1)];
        r.read_exact(&mut bytes)?;
        if &chunk[..4] == b"fmt " {
            if len < 16
                || bytes[14..16] != [32, 0]
                || bytes[4..8] != (RATE as u32).to_le_bytes()
                || !matches!(u16::from_le_bytes([bytes[0], bytes[1]]), 3 | 65534)
            {
                return Err(invalid());
            }
            let count = u16::from_le_bytes([bytes[2], bytes[3]]) as usize;
            if !(1..=2).contains(&count) {
                return Err(invalid());
            }
            ch = Some(count);
        }
    }
    Err(invalid())
}
fn analyze_stream(input: impl Read, tx: std::sync::mpsc::SyncSender<Arc<Bars>>) -> io::Result<()> {
    let mut reader = BufReader::new(input);
    let ch = channels(&mut reader)?;
    let mut fft = Transform::new();
    let mut samples = vec![[0.; 2]; N];
    let mut raw = vec![0; N / 2 * ch * 4];
    let mut offset = N / 2;
    let mut remaining = 0isize;
    loop {
        let bytes = &mut raw[..(N - offset) * ch * 4];
        let mut n = 0;
        while n < bytes.len() {
            match reader.read(&mut bytes[n..])? {
                0 => break,
                count => n += count,
            }
        }
        remaining += (n / (ch * 4)) as isize;
        if remaining <= 0 {
            break;
        }
        bytes[n..].fill(0);
        for (s, frame) in samples[offset..].iter_mut().zip(bytes.chunks_exact(4 * ch)) {
            for (out, chunk) in s.iter_mut().zip(frame.chunks_exact(4)) {
                *out = f32::from_le_bytes(chunk.try_into().unwrap());
            }
        }
        if tx.send(fft.analyze(&samples, ch)).is_err() {
            break;
        }
        remaining -= HOP as isize;
        samples.copy_within(HOP.., 0);
        offset = N - HOP;
    }
    Ok(())
}

pub struct Analyzer {
    proc: Child,
    pub path: String,
    pub next: f64,
    start: f64,
    index: u64,
    previous: Option<Arc<Bars>>,
    ahead: Option<Arc<Bars>>,
    displayed: Option<f64>,
    rx: Receiver<Arc<Bars>>,
    pub ended: bool,
}
impl Drop for Analyzer {
    fn drop(&mut self) {
        let _ = self.proc.kill();
        let _ = self.proc.wait();
    }
}
impl Analyzer {
    pub fn new(path: String, start: f64) -> Option<Self> {
        let mut proc = cmd(media_tool("ffmpeg"))
            .args([
                "-nostdin",
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-ss",
                &start.to_string(),
                "-i",
                &path,
                "-map",
                "0:a:0",
                "-map_metadata",
                "-1",
                "-af",
                "aformat=channel_layouts=mono|stereo",
                "-ar",
                "44100",
                "-c:a",
                "pcm_f32le",
                "-f",
                "wav",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let pipe = proc.stdout.take()?;
        let (tx, rx) = sync_channel(12);
        std::thread::spawn(move || {
            if let Err(e) = analyze_stream(pipe, tx) {
                eprintln!("Spectrum: {e}");
            }
        });
        Some(Self {
            proc,
            path,
            next: start,
            start,
            index: 0,
            previous: None,
            ahead: None,
            displayed: None,
            rx,
            ended: false,
        })
    }
    pub fn due(&mut self, pos: f64) -> Option<Arc<Bars>> {
        if self.ended || self.displayed == Some(pos) {
            return None;
        }
        let mut consumed = 0usize;
        loop {
            if self.ahead.is_none() {
                match self.rx.try_recv() {
                    Ok(frame) => self.ahead = Some(frame),
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        if pos >= self.next {
                            STARVED.with(|n| n.set(n.get() + 1));
                        }
                        break;
                    }
                    Err(_) => {
                        self.ended = true;
                        break;
                    }
                }
            }
            if self.next > pos + 1e-8 {
                break;
            }
            self.previous = self.ahead.take();
            self.index += 1;
            consumed += 1;
            self.next = self.start + self.index as f64 * STEP;
        }
        if consumed > 1 {
            SKIPPED.with(|n| n.set(n.get() + consumed - 1));
        }
        let left = self.previous.as_ref()?;
        let Some(right) = self.ahead.as_ref() else {
            if consumed == 0 {
                return None;
            }
            self.displayed = Some(self.next - STEP);
            return Some(left.clone());
        };
        self.displayed = Some(pos);
        Some(interpolate(
            left,
            right,
            ((pos - self.next + STEP) / STEP).clamp(0., 1.) as f32,
        ))
    }
}

// Sample at the actual presentation time. A 120 Hz screen receives an
// intermediate height between the two 60 Hz analyses, without extra decoding.
fn interpolate(left: &Arc<Bars>, right: &Arc<Bars>, t: f32) -> Arc<Bars> {
    let weight = (t * 256.).round() as u32;
    if weight == 0 {
        return left.clone();
    }
    if weight >= 256 {
        return right.clone();
    }
    let mut result = Arc::new([[0; 2]; WIDTH]);
    for ((out, l), r) in Arc::get_mut(&mut result)
        .unwrap()
        .iter_mut()
        .zip(left.iter())
        .zip(right.iter())
    {
        for ch in 0..2 {
            out[ch] = ((l[ch] as u32 * (256 - weight) + r[ch] as u32 * weight + 128) >> 8) as u8;
        }
    }
    result
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn between_frames() {
    let l = Arc::new([[0, 180]; WIDTH]);
    let r = Arc::new([[180, 0]; WIDTH]);
    assert_eq!(interpolate(&l, &r, 0.25)[500], [45, 135]);
    assert_eq!(interpolate(&l, &r, 0.5)[0], [90, 90]);
    assert_eq!(interpolate(&l, &r, 1.)[1199], [180, 0]);
}
// Merge equal adjacent columns. Draw the overlap once using the original OR mix.
pub fn paint(bars: &Bars, bounds: Bounds<Pixels>, w: &mut Window) {
    record_paint(bars);
    // Keep narrow peaks visible when several source columns share a physical pixel.
    let scale = w.scale_factor();
    let width = ((f32::from(bounds.size.width) * scale).round() as usize).clamp(1, WIDTH);
    let mut reduced = [[0u8; 2]; WIDTH];
    let bars = if width < WIDTH {
        for (i, col) in bars.iter().enumerate() {
            let dst = &mut reduced[i * width / WIDTH];
            dst[0] = dst[0].max(col[0]);
            dst[1] = dst[1].max(col[1]);
        }
        &reduced
    } else {
        bars
    };
    let step = bounds.size.width / width as f32;
    // Paint the solid right channel behind the left channel's gradient.
    let back = rgb(0xb81018).into();
    let front = linear_gradient(
        0.,
        linear_color_stop(rgb(0xffdf24), 0.),
        linear_color_stop(rgb(0xff5714), 1.),
    );
    let mut x = 0;
    while x < width {
        let [left, right] = bars[x];
        let mut end = x + 1;
        while end < width && bars[end] == [left, right] {
            end += 1;
        }
        let mut layer = |level: u8, color: Background| {
            let height = (bounds.size.height * (level as f32 / ROWS)).max(px(1. / scale));
            w.paint_quad(fill(
                Bounds::new(
                    point(bounds.origin.x + step * x as f32, bounds.bottom() - height),
                    size(step * (end - x) as f32, height),
                ),
                color,
            ));
        };
        if right > left {
            layer(right, back);
        }
        if left > 0 {
            layer(left, front);
        }
        x = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tone(bin: usize, gain: f32, i: usize) -> f32 {
        gain * (std::f64::consts::TAU * bin as f64 * i as f64 / N as f64).sin() as f32
    }
    #[::core::prelude::v1::test]
    fn silence_and_clock() {
        let data = vec![[0.; 2]; N];
        let bars = Transform::new().analyze(&data, 2);
        assert!(bars.iter().all(|p| *p == [0, 0]));
        assert_eq!(hz_fraction(0.), 0.);
        assert!(hz_fraction(22050.) > 0.999);
    }
    #[::core::prelude::v1::test]
    fn stereo_levels_and_decay() {
        let mut fft = Transform::new();
        let pcm = (0..N)
            .map(|i| [tone(93, 0.4, i), tone(400, 0.04, i)])
            .collect::<Vec<_>>();
        let bars = fft.analyze(&pcm, 2);
        for (ch, bin, gain) in [(0, 93, 0.4f32), (1, 400, 0.04)] {
            let col = (fraction(bin as f32) * WIDTH as f32) as usize;
            let expected = bar_fraction(20. * (gain * 2. / 3.).log10()) * ROWS;
            assert!((bars[col][ch] as f32 - expected).abs() < 2.);
            assert_eq!(bars[col][1 - ch], 0);
        }
        let silence = vec![[0.; 2]; N];
        let falling = fft.analyze(&silence, 2);
        let peak = |b: &Bars| b.iter().map(|v| v[0]).max().unwrap();
        assert!(peak(&falling) < peak(&bars) && peak(&falling) > 0);
        for _ in 0..10 {
            fft.analyze(&silence, 2);
        }
        assert_eq!(peak(&fft.analyze(&silence, 2)), 0);
    }
    #[::core::prelude::v1::test]
    fn native_matches_legacy_peaks() {
        for (hz, db) in [(100., -20.), (1000., -75.), (1000., -45.), (8000., -15.)] {
            let gain = 10f64.powf(db / 20.);
            let pcm = (0..N)
                .map(|i| {
                    [
                        (gain * (std::f64::consts::TAU * hz * i as f64 / RATE as f64).sin()) as f32,
                        0.,
                    ]
                })
                .collect::<Vec<_>>();
            let bars = Transform::new().analyze(&pcm, 1);
            let mut legacy = cmd(media_tool("ffmpeg"))
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("aevalsrc={gain}*sin(2*PI*{hz}*t):s=44100:d=0.6"),
                    "-filter_complex",
                    &format!(
                        "[0:a:0]{},format=bgra[out]",
                        include_str!("spectrum.txt").trim()
                    ),
                    "-map",
                    "[out]",
                    "-ss",
                    "0.4",
                    "-frames:v",
                    "1",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ])
                .output()
                .unwrap()
                .stdout;
            assert_eq!(legacy.len(), WIDTH * 180 * 4);
            shape_spectrum(&mut legacy);
            let (x, height) = (0..WIDTH)
                .map(|x| {
                    (
                        x,
                        legacy
                            .chunks_exact(WIDTH * 4)
                            .filter(|row| row[x * 4 + 2] > 100)
                            .count(),
                    )
                })
                .max_by_key(|v| v.1)
                .unwrap();
            let (nx, nh) = bars.iter().enumerate().max_by_key(|(_, v)| v[0]).unwrap();
            assert!(
                x.abs_diff(nx) <= 5 && height.abs_diff(nh[0] as usize) <= 3,
                "{hz} Hz {db} dB: old {x} {height}, new {nx} {nh:?}"
            );
            assert!(bars.iter().all(|b| b[1] == 0));
        }
    }
    #[::core::prelude::v1::test]
    fn decoder_cadence_and_seek() {
        let path = std::env::temp_dir().join(format!("spectrum-{}.wav", uuid::Uuid::new_v4()));
        let status = cmd(media_tool("ffmpeg"))
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "aevalsrc=0.1*sin(2*PI*1000*t)|0:s=48000:d=2",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let mut a = Analyzer::new(path.to_string_lossy().into_owned(), 1.).unwrap();
        let begin = std::time::Instant::now();
        let mut count = 0;
        while !a.ended && begin.elapsed() < Duration::from_secs(6) {
            if let Some(b) = a.due(1. + count as f64 * STEP) {
                assert!(b.iter().any(|v| v[0] > 0));
                assert!(b.iter().all(|v| v[1] == 0));
                count += 1;
            } else {
                std::thread::sleep(Duration::from_millis(1))
            }
        }
        drop(a);
        std::fs::remove_file(path).unwrap();
        assert_eq!(count, 60);
        eprintln!(
            "60 frames with 48 kHz decode and seek in {:?}",
            begin.elapsed()
        );
    }
}

// Optional paint-timing probe. No track metadata or samples are logged.
thread_local! { static STARVED:std::cell::Cell<usize>=const {std::cell::Cell::new(0)};
static SKIPPED:std::cell::Cell<usize>=const {std::cell::Cell::new(0)};
static BROWSER_RENDERS:std::cell::Cell<u64>=const {std::cell::Cell::new(0)}; }
pub fn note_browser() {
    BROWSER_RENDERS.with(|v| v.set(v.get() + 1));
}
fn record_paint(bars: &Bars) {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ENABLED.get_or_init(|| std::env::var_os("CRATELOG_SPECTRUM_STATS").is_some()) {
        return;
    }
    use std::{cell::RefCell, time::Instant};
    #[derive(Default)]
    struct Stats {
        last: Option<(Instant, usize)>,
        deltas: Vec<u128>,
    }
    thread_local! {static STATS:RefCell<Stats>=RefCell::new(Stats::default());}
    STATS.with_borrow_mut(|s| {
        let key = bars.as_ptr() as usize;
        if s.last.is_some_and(|(_, prev)| prev == key) {
            return;
        }
        let now = Instant::now();
        if let Some((last, _)) = s.last.replace((now, key)) {
            let us = now.duration_since(last).as_micros();
            if us > 500_000 {
                eprintln!("spectrum: paint gap {:.0} ms (includes pause or hidden window)",us as f64/1000.);
                s.deltas.clear();
                return;
            }
            s.deltas.push(us);
            if s.deltas.len() == 120 {
                s.deltas.sort_unstable();
                eprintln!(
                    "spectrum: {} browser renders, {} empty reads, {} skipped analyses, {:.1} unique paints/s, median {:.1} ms, p95 {:.1} ms, max {:.1} ms",
                    BROWSER_RENDERS.with(|n|n.replace(0)),
                    STARVED.with(|n|n.replace(0)),
                    SKIPPED.with(|n|n.replace(0)),
                    120e6 / s.deltas.iter().sum::<u128>() as f64,
                    s.deltas[60] as f64 / 1000.,
                    s.deltas[114] as f64 / 1000.,
                    s.deltas[119] as f64 / 1000.
                );
                s.deltas.clear();
            }
        }
    });
}
