use crate::{
    audio::Mic,
    web::{App, bad, ok},
};
use axum::{Json, extract::State, response::Response};
use serde::Serialize;
use std::{
    collections::VecDeque,
    io::{self, Read},
    path::Path,
    process::{Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicU8, Ordering},
    },
};

pub const ALL: u8 = 7;
const SOURCES: [&str; 8] = [
    "speex", "mics:1", "mics:2", "mics:3", "mics:4", "mics:5", "mics:6", "mics:all",
];
static REQUEST: AtomicU8 = AtomicU8::new(0);
static ACTIVE: AtomicU8 = AtomicU8::new(0);
static HISTORY: Mutex<VecDeque<Sample>> = Mutex::new(VecDeque::new());
static SAVE: Mutex<()> = Mutex::new(());

fn index(s: &str) -> Option<u8> {
    SOURCES.iter().position(|v| *v == s).map(|i| i as u8)
}
pub fn init(dir: &Path) {
    let n = std::fs::read_to_string(dir.join("capsula-input"))
        .ok()
        .and_then(|v| index(v.trim()))
        .unwrap_or(0);
    REQUEST.store(n, Ordering::Release);
    // Optionally share the same bounded history with local ADB diagnostics.
    // The launcher supplies a private directory on tmpfs.
    if let Some(dir) = std::env::var_os("CAPSULA_DIAGNOSTICS_DIR") {
        let path = Path::new(&dir).join("input.json");
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                let samples = HISTORY.lock().unwrap().clone();
                let bytes = serde_json::to_vec(&samples).unwrap();
                if let Err(e) = crate::settings::write_atomic(&path, &bytes, 0o600) {
                    log::warn!("Капсула: диагностика микрофона недоступна: {e}");
                    break;
                }
            }
        });
    }
}
pub fn active() -> u8 {
    ACTIVE.load(Ordering::Acquire)
}
#[derive(serde::Deserialize)]
pub struct Choice {
    source: String,
}
pub async fn select(State(app): State<App>, Json(choice): Json<Choice>) -> Response {
    let Some(n) = index(&choice.source) else {
        return bad("Неизвестный микрофон");
    };
    let _lock = SAVE.lock().unwrap();
    if let Err(e) = crate::settings::write_atomic(
        &app.data_dir.join("capsula-input"),
        choice.source.as_bytes(),
        0o600,
    ) {
        return bad(e.to_string());
    }
    REQUEST.store(n, Ordering::Release);
    ok()
}
pub async fn status(State(app): State<App>) -> Json<serde_json::Value> {
    let history = HISTORY.lock().unwrap().clone();
    Json(
        serde_json::json!({"source":SOURCES[REQUEST.load(Ordering::Acquire) as usize],
 "active":SOURCES[active() as usize],"online":app.engine.mic.online(),"muted":app.engine.mic.is_muted(),
 "sensitivity":app.store.wake_sensitivity(),"history":history}),
    )
}

fn extract(frame: &[u8], source: u8) -> Vec<i16> {
    let (stride, offset) = if source == 0 {
        (2, 0)
    } else {
        (12, 2 * (source as usize - 1))
    };
    frame
        .chunks_exact(stride)
        .map(|p| i16::from_le_bytes([p[offset], p[offset + 1]]))
        .collect()
}

pub fn capture(mic: &Mic) -> io::Result<()> {
    loop {
        let source = REQUEST.load(Ordering::Acquire);
        let multi = source != 0;
        let mut cmd = Command::new("parec");
        cmd.args([
            "--raw",
            "-d",
            if multi { "mics" } else { "speex" },
            "--format=s16le",
            "--rate=16000",
            "--latency-msec=80",
        ]);
        if multi {
            cmd.args([
                "--channels=6",
                "--channel-map=aux0,aux1,aux2,aux3,aux4,aux5",
                "--no-remix",
                "--no-remap",
            ]);
        } else {
            cmd.arg("--channels=1");
        }
        let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).spawn()?;
        let mut pipe = child.stdout.take().unwrap();
        let mut frame = vec![0; if multi { 1920 } else { 320 }];
        let mut previous = None;
        let mut filled = 0;
        let result = loop {
            let current = REQUEST.load(Ordering::Acquire);
            if (current != 0) != multi {
                break Ok(());
            }
            #[cfg(unix)]
            {
                use std::os::fd::AsRawFd;
                let mut fd = libc::pollfd {
                    fd: pipe.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                // A suspended source must not prevent switching back to speex.
                let ready = unsafe { libc::poll(&mut fd, 1, 250) };
                if ready == 0 {
                    continue;
                }
                if ready < 0 {
                    break Err(io::Error::last_os_error());
                }
            }
            match pipe.read(&mut frame[filled..]) {
                Ok(0) => break Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => filled += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => break Err(e),
            }
            if filled < frame.len() {
                continue;
            }
            filled = 0;
            if previous != Some(current) {
                ACTIVE.store(current, Ordering::Release);
                log::info!("Капсула: микрофон {}", SOURCES[current as usize]);
                previous = Some(current);
            }
            if current == ALL {
                let mut channels = Box::new([[0i16; 160]; 6]);
                for (i, samples) in frame.chunks_exact(12).enumerate() {
                    for (ch, pair) in samples.chunks_exact(2).enumerate() {
                        channels[ch][i] = i16::from_le_bytes([pair[0], pair[1]]);
                    }
                }
                // Keep one stable mono signal for the dialogue and other subscribers.
                mic.publish_input(channels[5].to_vec(), current, Some(channels));
            } else {
                let mono = extract(&frame, current);
                let wake = (current != 0).then(|| {
                    let samples: [i16; 160] = mono.as_slice().try_into().expect("10 ms mono");
                    Box::new([samples]) as crate::audio::WakeChannels
                });
                mic.publish_input(mono, current, wake);
            }
        };
        let _ = child.kill();
        let _ = child.wait();
        result?;
    }
}

#[derive(Clone, Serialize)]
struct Sample {
    time: u64,
    source: &'static str,
    rms: f64,
    peak: f64,
    clipped: usize,
    probability: Option<f32>,
    channels: Option<[f32; 6]>,
    baseline: Option<[f32; 6]>,
    baseline_hits: usize,
    hits: usize,
}

#[derive(Default)]
pub struct Meter {
    energy: f64,
    peak: i32,
    clipped: usize,
    count: usize,
    probability: Option<f32>,
    channels: Option<[f32; 6]>,
    baseline: Option<[f32; 6]>,
    baseline_hits: usize,
    hits: usize,
    source: u8,
}
impl Meter {
    pub fn switch(&mut self, source: u8) -> bool {
        if self.source == source {
            return false;
        }
        *self = Self {
            source,
            ..Default::default()
        };
        true
    }
    pub fn scores(&mut self, scores: [f32; 6]) {
        for (v, p) in self.channels.get_or_insert([0.; 6]).iter_mut().zip(scores) {
            *v = v.max(p)
        }
    }
    fn compare(&mut self, scores: [f32; 6], hit: bool) {
        for (v, p) in self.baseline.get_or_insert([0.; 6]).iter_mut().zip(scores) {
            *v = v.max(p);
        }
        self.baseline_hits += usize::from(hit);
    }
    pub fn observe(&mut self, pcm: &[i16], score: Option<f32>, hit: bool) {
        if let Some(sample) = self.push(pcm, score, hit) {
            let mut history = HISTORY.lock().unwrap();
            if history.len() >= 240 {
                history.pop_front();
            }
            history.push_back(sample);
        }
    }
    fn push(&mut self, pcm: &[i16], score: Option<f32>, hit: bool) -> Option<Sample> {
        for &v in pcm {
            self.energy += f64::from(v).powi(2);
            self.peak = self.peak.max(i32::from(v).abs());
            self.clipped += usize::from(v == i16::MAX || v == i16::MIN);
        }
        self.count += pcm.len();
        if let Some(p) = score {
            self.probability = Some(self.probability.unwrap_or_default().max(p));
        }
        self.hits += usize::from(hit);
        if self.count < 8000 {
            return None;
        }
        let s = Sample {
            time: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            source: SOURCES[self.source as usize],
            rms: 10.
                * (self.energy / self.count as f64 / 32768f64.powi(2))
                    .max(1e-12)
                    .log10(),
            peak: 20. * (self.peak as f64 / 32768.).max(1e-6).log10(),
            clipped: self.clipped,
            probability: self.probability,
            channels: self.channels,
            baseline: self.baseline,
            baseline_hits: self.baseline_hits,
            hits: self.hits,
        };
        *self = Self {
            source: self.source,
            ..Default::default()
        };
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_channels() {
        let bytes: Vec<_> = (0i16..960).flat_map(i16::to_le_bytes).collect();
        for i in 1..=6 {
            let out = extract(&bytes, i);
            assert_eq!(out.len(), 160);
            assert_eq!(out[159], 953 + i as i16);
        }
        assert_eq!(extract(&[0, 128, 255, 127], 0), [i16::MIN, i16::MAX]);
        assert_eq!(index("mics:7"), None);
        assert_eq!(index("mics:0"), None);
    }
    #[test]
    fn half_second() {
        let mut m = Meter::default();
        assert!(m.push(&[0; 4000], Some(0.7), true).is_none());
        let s = m.push(&[i16::MIN; 4000], Some(0.1), false).unwrap();
        assert!((s.rms + 3.0103).abs() < 0.001);
        assert_eq!(s.peak, 0.);
        assert_eq!(s.clipped, 4000);
        assert_eq!(s.probability, Some(0.7));
        assert_eq!(s.hits, 1);
        m.push(&[1; 160], Some(1.), false);
        assert!(m.switch(3));
        let s = m.push(&[0; 8000], None, false).unwrap();
        assert_eq!(s.source, "mics:3");
        assert!(s.probability.is_none());
        assert_eq!(s.rms, -120.);
    }
}

const THRESHOLD: f32 = 0.90;

#[derive(Default)]
struct RawFilter {
    #[cfg(feature = "capsula")]
    state: [f32; 3],
}

impl RawFilter {
    fn process(&mut self, frame: &mut [i16; 160], gain: i64) {
        #[cfg(feature = "capsula")]
        {
            unsafe extern "C" {
                fn capsula_raw_wake(state: *mut f32, pcm: *mut i16, count: usize);
            }
            // SAFETY: both arrays are exclusively borrowed, the C function uses
            // exactly three state floats and count samples and retains no pointers.
            unsafe {
                capsula_raw_wake(self.state.as_mut_ptr(), frame.as_mut_ptr(), frame.len());
            }
        }
        jarvis_dsp::audio::gain_pcm(frame, gain);
    }
}

#[derive(Default)]
struct Bank {
    models: Vec<crate::wake::Detector>,
    cooldown: usize,
    above: bool,
}

impl Bank {
    fn feed(&mut self, frames: &[[i16; 160]], filtered: bool) -> [f32; 6] {
        if self.models.is_empty() {
            // The first second is model warm-up (kws/train.py, WARM).
            // decide() decrements before testing, so skip exactly 100 frames.
            self.cooldown = 101;
            self.models = (0..6)
                .map(|_| crate::wake::Detector::builtin_jarvis())
                .collect();
        }
        std::array::from_fn(|i| {
            let model = &mut self.models[i];
            model.feed_secondary(&frames[i], None, filtered);
            model.last_prob()
        })
    }
    fn decide(&mut self, scores: [f32; 6]) -> Option<(usize, f32)> {
        let (ch, prob) = scores
            .into_iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        let rising = prob >= THRESHOLD && !self.above;
        self.above = prob >= THRESHOLD;
        self.cooldown = self.cooldown.saturating_sub(1);
        if !rising || self.cooldown != 0 {
            return None;
        }
        self.cooldown = 150;
        Some((ch, prob))
    }
}

#[derive(Default)]
pub struct ArrayDetector {
    filters: [RawFilter; 6],
    primary: Bank,
    baseline: Option<Bank>,
}

impl ArrayDetector {
    pub fn new(compare: bool) -> Self {
        Self {
            baseline: compare.then(Bank::default),
            ..Self::default()
        }
    }
    pub fn single(&mut self, pcm: &mut [i16; 160], gain: i64) {
        self.filters[0].process(pcm, gain);
    }
    pub fn feed(
        &mut self,
        frames: &mut [[i16; 160]],
        gain: i64,
        meter: &mut Meter,
    ) -> (Option<crate::wake::WakeHit>, f32) {
        if let Some(baseline) = &mut self.baseline {
            let mut raw = [[0i16; 160]; 6];
            raw.copy_from_slice(frames);
            for channel in &mut raw {
                jarvis_dsp::audio::gain_pcm(channel, gain);
            }
            let scores = baseline.feed(&raw, false);
            meter.compare(scores, baseline.decide(scores).is_some());
        }
        for (filter, channel) in self.filters.iter_mut().zip(frames.iter_mut()) {
            filter.process(channel, gain);
        }
        let scores = self.primary.feed(frames, true);
        meter.scores(scores);
        let hit = self.primary.decide(scores).map(|(ch, prob)| {
            log::info!("Капсула: микрофон №{}, оценка {:.4}", ch + 1, prob);
            crate::wake::WakeHit {
                key: "jarvis".into(),
                phrase: "Джарвис".into(),
                profile_id: None,
                prob,
                is_default: true,
            }
        });
        (hit, scores.into_iter().fold(0., f32::max))
    }
}

#[test]
fn shared_threshold() {
    let mut d = Bank::default();
    assert!(d.decide([0.899; 6]).is_none());
    assert_eq!(d.decide([0., 0.90, 0., 0., 0., 0.96]).unwrap().1, 0.96);
    d.decide([0.; 6]);
    assert!(d.decide([0.95; 6]).is_none());
    for _ in 0..150 {
        assert!(d.decide([0.95; 6]).is_none());
    }
    d.decide([0.; 6]);
    assert!(d.decide([0.90; 6]).is_some());
}

#[test]
#[cfg(feature = "capsula")]
fn raw_filter_rejects_dc_and_does_not_share_channel_state() {
    let mut a = RawFilter::default();
    let mut b = RawFilter::default();
    let mut frame = [100i16; 160];
    a.process(&mut frame, 0);
    assert_eq!(frame[0], 800);
    assert!(frame[159].abs() < 2);
    let mut next = [100; 160];
    a.process(&mut next, 0);
    assert!(next[0].abs() < 2);
    let mut fresh = [100; 160];
    b.process(&mut fresh, 0);
    assert_eq!(frame, fresh);
    let mut loud = [0; 160];
    loud[0] = i16::MIN;
    RawFilter::default().process(&mut loud, 0);
    assert_eq!(loud[0], i16::MIN);
}

#[test]
#[cfg(feature = "capsula")]
fn comparison_uses_the_previous_input_and_cannot_trigger_the_ring() {
    use jarvis_dsp::Wake;
    let mut old =
        jarvis_dsp::kws::Kws::load(crate::wake_profiles::BUILTIN_JARVIS, Box::new(|| 10)).unwrap();
    let mut both = ArrayDetector::new(true);
    let mut primary = ArrayDetector::new(false);
    let mut primary_meter = Meter::default();
    for i in 0..12 {
        let mut frame = [[0i16; 160]; 6];
        frame[0] = std::array::from_fn(|j| ((i * 160 + j) % 53) as i16 * 73 - 1200);
        let mut control = frame;
        let mut raw = frame[0];
        jarvis_dsp::audio::gain_pcm(&mut raw, 6);
        old.feed(&raw);
        let mut meter = Meter::default();
        let live = both.feed(&mut frame, 6, &mut meter);
        assert_eq!(primary.feed(&mut control, 6, &mut primary_meter), live);
        assert_eq!(meter.baseline.unwrap()[0], old.last_prob());
        assert_eq!(frame[1], [0; 160]);
        assert_ne!(frame[0], raw);
        assert!(primary_meter.baseline.is_none());
    }
}

#[test]
fn startup_scores_are_visible_but_cannot_trigger_before_warmup() {
    let mut bank = Bank::default();
    bank.feed(&[[0; 160]; 6], true);
    for n in 0..100 {
        let p = if n % 2 == 0 { 0.95 } else { 0. };
        assert!(bank.decide([p; 6]).is_none());
    }
    assert!(bank.decide([0.95; 6]).is_some());
}
