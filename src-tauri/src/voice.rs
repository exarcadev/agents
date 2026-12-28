//! Voice input: tap the mic, talk, and the words land in the text box.
//!
//! Everything runs on this computer. The microphone is read with cpal and the
//! speech is turned into text by Whisper large-v3-turbo (whisper.cpp, Metal on
//! Apple silicon). Nothing is sent anywhere and no AI usage is spent. The model
//! (about 870 MB) is downloaded once, on first use, into the app data folder.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;

/// Whisper large-v3-turbo, 8-bit: near-identical accuracy to the full model at
/// about half the size. Handles 99 languages.
const MODEL_FILE: &str = "ggml-large-v3-turbo-q8_0.bin";
const MODEL_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q8_0.bin";
const MODEL_APPROX_BYTES: u64 = 874_000_000;
/// Whisper wants 16 kHz mono.
const WHISPER_RATE: u32 = 16_000;
/// Longest single recording kept (10 minutes); later audio is dropped.
const MAX_SECONDS: usize = 600;
/// Words that help Whisper spell names right in this app.
const VOCAB_PROMPT: &str = "Exarca Agents, Claude, Codex, Gemini, Antigravity, Council, Brief, Plan, Research, Build, Review.";

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatus {
    /// The speech model is on disk and voice input can be used.
    pub ready: bool,
    pub recording: bool,
    /// While the one-time download runs: bytes so far and expected.
    pub downloading: Option<(u64, u64)>,
    /// The last download error, if any.
    pub error: Option<String>,
    pub model_mb: u64,
}

struct Recording {
    stop: mpsc::Sender<()>,
    thread: JoinHandle<Result<(Vec<f32>, u32)>>,
}

#[derive(Default)]
struct Download {
    running: bool,
    total: u64,
    error: Option<String>,
}

pub struct Voice {
    dir: PathBuf,
    recording: Mutex<Option<Recording>>,
    /// Loudness of the last chunk of audio, 0..1, for the live indicator.
    level: Arc<AtomicU32>,
    download: Arc<Mutex<Download>>,
    model: Arc<Mutex<Option<Arc<whisper_rs::WhisperContext>>>>,
    loading: Arc<AtomicBool>,
}

impl Voice {
    pub fn new(app_data: &Path) -> Self {
        whisper_rs::install_logging_hooks();
        Self {
            dir: app_data.join("voice"),
            recording: Mutex::new(None),
            level: Arc::new(AtomicU32::new(0)),
            download: Arc::new(Mutex::new(Download::default())),
            model: Arc::new(Mutex::new(None)),
            loading: Arc::new(AtomicBool::new(false)),
        }
    }

    fn model_path(&self) -> PathBuf {
        self.dir.join(MODEL_FILE)
    }

    pub fn status(&self) -> VoiceStatus {
        let d = self.download.lock().unwrap();
        let downloading = d.running.then(|| {
            let done = std::fs::metadata(self.dir.join(format!("{MODEL_FILE}.part"))).map(|m| m.len()).unwrap_or(0);
            (done, d.total.max(done))
        });
        VoiceStatus {
            ready: self.model_path().exists(),
            recording: self.recording.lock().unwrap().is_some(),
            downloading,
            error: d.error.clone(),
            model_mb: MODEL_APPROX_BYTES / 1_000_000,
        }
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    /// Start the one-time model download in the background (resumes a partial one).
    pub fn download(&self) -> Result<()> {
        if self.model_path().exists() {
            return Ok(());
        }
        {
            let mut d = self.download.lock().unwrap();
            if d.running {
                return Ok(());
            }
            *d = Download { running: true, total: MODEL_APPROX_BYTES, error: None };
        }
        std::fs::create_dir_all(&self.dir)?;
        let dir = self.dir.clone();
        let state = self.download.clone();
        std::thread::spawn(move || {
            let result = fetch_model(&dir, &state);
            let mut d = state.lock().unwrap();
            d.running = false;
            d.error = result.err().map(|e| format!("{e:#}"));
        });
        Ok(())
    }

    /// Load Whisper in the background so it is warm when the recording stops.
    fn warm_up(&self) {
        if self.model.lock().unwrap().is_some() || self.loading.swap(true, Ordering::SeqCst) {
            return;
        }
        let path = self.model_path();
        let slot = self.model.clone();
        let loading = self.loading.clone();
        std::thread::spawn(move || {
            if let Ok(ctx) = load_model(&path) {
                *slot.lock().unwrap() = Some(Arc::new(ctx));
            }
            loading.store(false, Ordering::SeqCst);
        });
    }

    fn context(&self) -> Result<Arc<whisper_rs::WhisperContext>> {
        // Wait for a warm-up already under way rather than loading twice.
        while self.loading.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let mut slot = self.model.lock().unwrap();
        if let Some(ctx) = slot.as_ref() {
            return Ok(ctx.clone());
        }
        let ctx = Arc::new(load_model(&self.model_path())?);
        *slot = Some(ctx.clone());
        Ok(ctx)
    }

    pub fn start(&self) -> Result<()> {
        if !self.model_path().exists() {
            bail!("The speech model isn't downloaded yet.");
        }
        let mut rec = self.recording.lock().unwrap();
        if rec.is_some() {
            return Ok(());
        }
        self.warm_up();
        let (stop_tx, stop_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let level = self.level.clone();
        level.store(0f32.to_bits(), Ordering::Relaxed);
        let thread = std::thread::spawn(move || record(stop_rx, ready_tx, level));
        // Surface "no microphone" and similar errors right away.
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                let _ = thread.join();
                return Err(anyhow!(e));
            }
            Err(_) => {
                let _ = stop_tx.send(());
                bail!("The microphone didn't start. Check System Settings > Privacy & Security > Microphone.");
            }
        }
        *rec = Some(Recording { stop: stop_tx, thread });
        Ok(())
    }

    fn take_audio(&self) -> Result<(Vec<f32>, u32)> {
        let rec = self.recording.lock().unwrap().take().ok_or_else(|| anyhow!("Not recording."))?;
        let _ = rec.stop.send(());
        rec.thread.join().map_err(|_| anyhow!("The recorder stopped unexpectedly."))?
    }

    pub fn cancel(&self) {
        let _ = self.take_audio();
    }

    /// Stop recording and return the text that was said.
    pub fn stop(&self) -> Result<String> {
        let (audio, rate) = self.take_audio()?;
        if !audio.is_empty() && audio.iter().all(|s| *s == 0.0) {
            bail!("Exarca Agents can't hear the microphone. Allow it in System Settings > Privacy & Security > Microphone, then try again.");
        }
        let audio = resample(&audio, rate, WHISPER_RATE);
        if audio.len() < WHISPER_RATE as usize / 4 || rms(&audio) < 0.002 {
            return Ok(String::new()); // too short or silent: nothing to type
        }
        let ctx = self.context()?;
        transcribe(&ctx, &audio)
    }
}

fn fetch_model(dir: &Path, state: &Arc<Mutex<Download>>) -> Result<()> {
    // Ask for the size first so the progress bar is accurate.
    if let Ok(out) = std::process::Command::new("curl").args(["-sIL", MODEL_URL]).output() {
        let head = String::from_utf8_lossy(&out.stdout);
        let size = head
            .lines()
            .filter_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim().eq_ignore_ascii_case("content-length").then(|| v.trim().parse::<u64>().ok())?
            })
            .last();
        if let Some(size) = size.filter(|s| *s > 100_000_000) {
            state.lock().unwrap().total = size;
        }
    }
    let part = dir.join(format!("{MODEL_FILE}.part"));
    let status = std::process::Command::new("curl")
        .args(["-fsSL", "--retry", "3", "-C", "-", "-o"])
        .arg(&part)
        .arg(MODEL_URL)
        .status()
        .context("couldn't run curl")?;
    if !status.success() {
        bail!("The download didn't finish. Check the internet connection and try again.");
    }
    let got = std::fs::metadata(&part)?.len();
    if got < 100_000_000 {
        let _ = std::fs::remove_file(&part);
        bail!("The download came back incomplete. Try again.");
    }
    // Make sure the file really is a Whisper model before keeping it.
    if let Err(e) = load_model(&part) {
        let _ = std::fs::remove_file(&part);
        bail!("The downloaded model didn't load ({e:#}). Try again.");
    }
    std::fs::rename(&part, dir.join(MODEL_FILE))?;
    Ok(())
}

fn load_model(path: &Path) -> Result<whisper_rs::WhisperContext> {
    let mut params = whisper_rs::WhisperContextParameters::default();
    params.use_gpu(true);
    #[cfg(target_os = "macos")]
    params.flash_attn(true);
    whisper_rs::WhisperContext::new_with_params(path, params).map_err(|e| anyhow!("couldn't load the speech model: {e}"))
}

fn transcribe(ctx: &whisper_rs::WhisperContext, audio: &[f32]) -> Result<String> {
    use whisper_rs::{FullParams, SamplingStrategy};
    let mut params = FullParams::new(SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 });
    params.set_language(Some("auto"));
    params.set_translate(false);
    params.set_initial_prompt(VOCAB_PROMPT);
    params.set_no_context(true);
    params.set_suppress_blank(true);
    params.set_suppress_nst(true);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_special(false);
    params.set_print_timestamps(false);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
    params.set_n_threads(threads as i32);

    let mut state = ctx.create_state().map_err(|e| anyhow!("speech model error: {e}"))?;
    state.full(params, audio).map_err(|e| anyhow!("transcription failed: {e}"))?;
    let mut text = String::new();
    for seg in state.as_iter() {
        // Skip segments Whisper itself thinks are not speech.
        if seg.no_speech_probability() > 0.8 {
            continue;
        }
        if let Ok(s) = seg.to_str_lossy() {
            text.push_str(&s);
        }
    }
    Ok(clean_text(&text))
}

/// Trim Whisper's leading space and drop the stock phrases it invents for silence.
fn clean_text(raw: &str) -> String {
    let t = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = t.to_lowercase();
    let phantom = ["[blank_audio]", "(silence)", "[silence]", "[music]", "(music)"];
    if phantom.iter().any(|p| lower == *p) {
        return String::new();
    }
    t
}

/// Record from the default input until told to stop. Runs on its own thread
/// because the audio stream must stay on the thread that made it.
fn record(stop: mpsc::Receiver<()>, ready: mpsc::Sender<Result<(), String>>, level: Arc<AtomicU32>) -> Result<(Vec<f32>, u32)> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::SampleFormat;

    let setup = || -> Result<(cpal::Stream, Arc<Mutex<Vec<f32>>>, u32)> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or_else(|| anyhow!("No microphone found. Plug one in or pick one in System Settings > Sound > Input."))?;
        let config = device.default_input_config().map_err(|e| anyhow!("The microphone isn't available: {e}"))?;
        let rate = config.sample_rate();
        let channels = config.channels() as usize;
        let buf = Arc::new(Mutex::new(Vec::<f32>::with_capacity(rate as usize * 30)));
        let max = rate as usize * MAX_SECONDS;

        fn sink<T>(buf: Arc<Mutex<Vec<f32>>>, level: Arc<AtomicU32>, channels: usize, max: usize) -> impl FnMut(&[T], &cpal::InputCallbackInfo) + Send + 'static
        where
            T: cpal::SizedSample,
            f32: cpal::FromSample<T>,
        {
            move |data: &[T], _| {
                let mut b = buf.lock().unwrap();
                let mut peak = 0f32;
                for frame in data.chunks(channels.max(1)) {
                    // Mix all channels down to mono.
                    let s = frame.iter().map(|x| <f32 as cpal::FromSample<T>>::from_sample_(*x)).sum::<f32>() / frame.len() as f32;
                    peak = peak.max(s.abs());
                    if b.len() < max {
                        b.push(s);
                    }
                }
                level.store(peak.min(1.0).to_bits(), Ordering::Relaxed);
            }
        }

        let err = |e: cpal::Error| tracing::warn!("microphone: {e}");
        let cfg: cpal::StreamConfig = config.clone().into();
        let stream = match config.sample_format() {
            SampleFormat::F32 => device.build_input_stream(cfg, sink::<f32>(buf.clone(), level.clone(), channels, max), err, None),
            SampleFormat::I16 => device.build_input_stream(cfg, sink::<i16>(buf.clone(), level.clone(), channels, max), err, None),
            SampleFormat::I32 => device.build_input_stream(cfg, sink::<i32>(buf.clone(), level.clone(), channels, max), err, None),
            SampleFormat::U16 => device.build_input_stream(cfg, sink::<u16>(buf.clone(), level.clone(), channels, max), err, None),
            other => bail!("This microphone's format ({other}) isn't supported."),
        }
        .map_err(|e| anyhow!("The microphone didn't start: {e}"))?;
        stream.play().map_err(|e| anyhow!("The microphone didn't start: {e}"))?;
        Ok((stream, buf, rate))
    };

    let (stream, buf, rate) = match setup() {
        Ok(v) => {
            let _ = ready.send(Ok(()));
            v
        }
        Err(e) => {
            let _ = ready.send(Err(format!("{e:#}")));
            return Err(e);
        }
    };
    let _ = stop.recv();
    drop(stream);
    let audio = std::mem::take(&mut *buf.lock().unwrap());
    Ok((audio, rate))
}

fn rms(a: &[f32]) -> f32 {
    if a.is_empty() {
        return 0.0;
    }
    (a.iter().map(|x| x * x).sum::<f32>() / a.len() as f32).sqrt()
}

/// Resample by averaging the input over each output sample's span (a box
/// low-pass, so downsampling doesn't alias) with linear weights at the edges.
fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let out_len = (input.len() as f64 / ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);
    if ratio < 1.0 {
        // Upsampling: plain linear interpolation.
        for i in 0..out_len {
            let pos = i as f64 * ratio;
            let j = pos.floor() as usize;
            let f = (pos - j as f64) as f32;
            let a = input[j];
            let b = *input.get(j + 1).unwrap_or(&a);
            out.push(a + (b - a) * f);
        }
        return out;
    }
    for i in 0..out_len {
        let start = i as f64 * ratio;
        let end = start + ratio;
        let mut sum = 0f64;
        let mut weight = 0f64;
        let mut j = start.floor() as usize;
        while (j as f64) < end && j < input.len() {
            let lo = (j as f64).max(start);
            let hi = ((j + 1) as f64).min(end);
            let w = hi - lo;
            sum += input[j] as f64 * w;
            weight += w;
            j += 1;
        }
        out.push(if weight > 0.0 { (sum / weight) as f32 } else { 0.0 });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_48k_to_16k_keeps_length_and_tone() {
        let rate = 48_000;
        let tone: Vec<f32> = (0..rate).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5).collect();
        let out = resample(&tone, rate, 16_000);
        assert_eq!(out.len(), 16_000);
        // A 440 Hz tone survives with nearly the same loudness.
        assert!((rms(&out) - rms(&tone)).abs() < 0.02, "{} vs {}", rms(&out), rms(&tone));
    }

    #[test]
    fn resample_44k1_and_upsample() {
        assert_eq!(resample(&vec![0.1; 44_100], 44_100, 16_000).len(), 16_000);
        assert_eq!(resample(&vec![0.1; 8_000], 8_000, 16_000).len(), 16_000);
        assert!(resample(&vec![0.1; 44_100], 44_100, 16_000).iter().all(|s| (s - 0.1).abs() < 1e-5));
    }

    #[test]
    fn clean_text_drops_phantoms() {
        assert_eq!(clean_text(" Hello  there. "), "Hello there.");
        assert_eq!(clean_text(" [BLANK_AUDIO]"), "");
        assert_eq!(clean_text(" Thank you."), "Thank you.");
    }

    #[test]
    fn status_without_model() {
        let dir = std::env::temp_dir().join(format!("voice-test-{}", std::process::id()));
        let v = Voice::new(&dir);
        let s = v.status();
        assert!(!s.ready && !s.recording && s.downloading.is_none());
        assert!(v.start().is_err());
    }

    /// Runs Whisper end to end when VOICE_TEST_MODEL points at a ggml model.
    #[test]
    fn transcribe_with_model_if_given() {
        let Ok(path) = std::env::var("VOICE_TEST_MODEL") else { return };
        let ctx = load_model(Path::new(&path)).expect("model loads");
        let audio: Vec<f32> = (0..WHISPER_RATE * 2).map(|i| (i as f32 * 0.05).sin() * 0.1).collect();
        let text = transcribe(&ctx, &audio).expect("transcribes");
        println!("whisper said: {text:?}");
    }
}
