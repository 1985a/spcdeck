//! Real-time output through the system's default device (PipeWire/PulseAudio/ALSA via cpal).

use spcdeck_i18n::{tr, trf};
pub use crate::engine::{SharedPlayer, SharedVis};
use crate::player::VisState;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

#[derive(Default)]
struct StreamState {
    active: AtomicBool,
    frames: AtomicUsize,
    measured_rate: AtomicUsize,
    gaps: AtomicUsize,
    recovered: AtomicUsize,
    late: AtomicUsize,
    errors: AtomicUsize,
}

/// Callback demand measured against monotonic time. Count complete intervals
/// between calls, excluding the startup prefill and long suspensions.
#[derive(Default)]
struct OutputClock {
    start: Option<Instant>,
    last: Option<Instant>,
    frames: usize,
}

impl OutputClock {
    fn observe(&mut self, now: Instant, frames: usize, state: &StreamState) {
        if self.last.replace(now).is_some_and(|last| now.duration_since(last) > Duration::from_secs(1)) {
            self.start = None;
            state.measured_rate.store(0, Ordering::Relaxed);
        }
        let Some(start) = self.start else {
            self.start = Some(now + Duration::from_secs(1));
            self.frames = 0;
            return;
        };
        if now < start {
            return;
        }
        if self.frames == 0 {
            self.start = Some(now);
        } else if now.duration_since(start) >= Duration::from_secs(6) {
            let hz = (self.frames as f64 / now.duration_since(start).as_secs_f64()).round() as usize;
            state.measured_rate.store(hz, Ordering::Relaxed);
            self.start = Some(now);
            self.frames = 0;
        }
        self.frames += frames;
    }
}

pub struct AudioOutput {
    state: Arc<StreamState>,
    fallback: bool,
    _stream: cpal::Stream,
    pub sample_rate: u32,
    pub device_name: String,
}

fn callback<T: SizedSample + FromSample<f32> + 'static>(
    player: SharedPlayer,
    vis: SharedVis,
    rate: u32,
    channels: usize,
    state: Arc<StreamState>,
) -> impl FnMut(&mut [T], &cpal::OutputCallbackInfo) + Send + 'static {
    let mut fill = output_blocks(player, vis, rate, channels, state);
    move |data, _| fill(data)
}

fn output_blocks<T: SizedSample + FromSample<f32>>(
    player: SharedPlayer,
    vis: SharedVis,
    rate: u32,
    channels: usize,
    state: Arc<StreamState>,
) -> impl FnMut(&mut [T]) {
    let mut scratch: Vec<f32> = Vec::with_capacity(8192);
    let mut clock = OutputClock::default();
    let mut display = VisState { wave: Vec::with_capacity(512), dsp_regs: Vec::with_capacity(128), ..Default::default() };
    move |data: &mut [T]| {
        let frames = data.len() / channels;
        state.frames.store(frames, Ordering::Relaxed);
        if !state.active.load(Ordering::Acquire) {
            data.fill(T::from_sample(0.0));
            return;
        }
        let started = Instant::now();
        clock.observe(started, frames, &state);
        let period = Duration::from_secs_f64(frames as f64 / rate as f64);
        scratch.resize(frames * 2, 0.0);
        // UI reads (registers, RAM, position) usually last only microseconds.
        // A single failed try_lock used to silence the entire output block.
        // Allow at most a quarter of a period, capped at 3 ms, to recover it.
        let lock = player.try_lock().or_else(|| {
            let guard = player.try_lock_for((period / 4).min(Duration::from_millis(3)));
            if guard.is_some() {
                state.recovered.fetch_add(1, Ordering::Relaxed);
            }
            guard
        });
        let Some(mut guard) = lock else {
            state.gaps.fetch_add(1, Ordering::Relaxed);
            data.fill(T::from_sample(0.));
            return;
        };
        let Some(p) = guard.as_mut() else {
            data.fill(T::from_sample(0.));
            return;
        };
        p.render(&mut scratch, rate);
        p.capture_into(&mut display);
        drop(guard);
        for (i, frame) in data.chunks_mut(channels).enumerate() {
            let (l, r) = (scratch[i * 2], scratch[i * 2 + 1]);
            for (c, s) in frame.iter_mut().enumerate() {
                let v = match (channels, c) {
                    (1, _) => (l + r) * 0.5,
                    (_, 0) => l,
                    (_, 1) => r,
                    _ => 0.0,
                };
                *s = T::from_sample(v);
            }
        }
        if let Ok(mut g) = vis.try_lock() {
            std::mem::swap(&mut *g, &mut display);
        }
        if started.elapsed() > period {
            state.late.fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub fn devices() -> Vec<String> {
    cpal::default_host().output_devices().map(|ds| ds.filter_map(|d| d.description().ok().map(|s| s.to_string())).collect()).unwrap_or_default()
}
impl AudioOutput {
    pub fn open(player: SharedPlayer, vis: SharedVis) -> Result<Self, String> {
        Self::select(player, vis, "", 1024)
    }
    pub fn select(player: SharedPlayer, vis: SharedVis, name: &str, buffer: u32) -> Result<Self, String> {
        let out = Self::prepare(player, vis, name, buffer)?;
        out.activate();
        Ok(out)
    }
    pub(crate) fn activate(&self) {
        self.state.active.store(true, Ordering::Release);
    }
    pub fn observed_frames(&self) -> usize {
        self.state.frames.load(Ordering::Relaxed)
    }
    pub fn description(&self) -> String {
        let n = self.observed_frames();
        let rate = self.state.measured_rate.load(Ordering::Relaxed);
        let clock = if rate == 0 {
            tr("Midiendo ritmo de salida…").to_owned()
        } else {
            let percent = 100. * rate as f64 / self.sample_rate as f64;
            trf!("Salida medida · {rate} cuadros/s · {percent} % del ritmo solicitado", rate, percent = format!("{:.1}", percent))
        };
        let fallback = if self.fallback { tr(" · Auto por incompatibilidad") } else { "" };
        let block =
            if n == 0 { tr("Esperando audio").to_owned() } else { trf!("{n} muestras · {} ms", n, format!("{:.2}", n as f64 * 1000. / self.sample_rate as f64)) };
        trf!("{} · {} Hz{fallback}\n{clock}\n{block} · Bloques recuperados {}\nOmitidos {} · Fuera de plazo {} · Errores {}", self.device_name, self.sample_rate, fallback, clock, block, self.state.recovered.load(Ordering::Relaxed), self.state.gaps.load(Ordering::Relaxed), self.state.late.load(Ordering::Relaxed), self.state.errors.load(Ordering::Relaxed))
    }
    // Start suspended so the previous stream can keep playing if the new device fails.
    pub(crate) fn prepare(player: SharedPlayer, vis: SharedVis, name: &str, buffer: u32) -> Result<Self, String> {
        let host = cpal::default_host();
        let dev = if name.is_empty() {
            host.default_output_device()
        } else {
            host.output_devices().map_err(|e| e.to_string())?.find(|d| d.description().is_ok_and(|s| s.to_string() == name))
        }
        .ok_or(tr("no se encontró ningún dispositivo de audio"))?;
        let device_name = dev.description().map(|d| d.to_string()).unwrap_or_else(|_| tr("salida predeterminada").into());
        let supported = dev.default_output_config().map_err(|e| trf!("configuración de audio: {e}", e))?;
        let format = supported.sample_format();
        let mut config = supported.config();
        config.buffer_size = if buffer == 0 { cpal::BufferSize::Default } else { cpal::BufferSize::Fixed(buffer.clamp(64, 4096)) };
        let rate = config.sample_rate;
        let ch = config.channels as usize;
        let state = Arc::new(StreamState::default());
        let build = |config: cpal::StreamConfig| -> Result<cpal::Stream, cpal::Error> {
            let stats = state.clone();
            let err = move |e| {
                stats.errors.fetch_add(1, Ordering::Relaxed);
                eprintln!("{}", trf!("error de audio: {e}", e));
            };
            match format {
                SampleFormat::F32 => {
                    dev.build_output_stream(config, callback::<f32>(player.clone(), vis.clone(), rate, ch, state.clone()), err, None)
                }
                SampleFormat::I16 => {
                    dev.build_output_stream(config, callback::<i16>(player.clone(), vis.clone(), rate, ch, state.clone()), err, None)
                }
                SampleFormat::U16 => {
                    dev.build_output_stream(config, callback::<u16>(player.clone(), vis.clone(), rate, ch, state.clone()), err, None)
                }
                SampleFormat::I32 => {
                    dev.build_output_stream(config, callback::<i32>(player.clone(), vis.clone(), rate, ch, state.clone()), err, None)
                }
                _ => dev.build_output_stream(config, callback::<f32>(player.clone(), vis.clone(), rate, ch, state.clone()), err, None),
            }
        };
        // Some backends refuse a fixed buffer size; retry with the default one.
        let mut fallback = false;
        let stream = build(config).or_else(|e| {
            if buffer == 0 {
                return Err(e);
            }
            fallback = true;
            let mut c = config;
            c.buffer_size = cpal::BufferSize::Default;
            build(c)
        });
        let stream = stream.map_err(|e| trf!("no se pudo abrir el audio: {e}", e))?;
        stream.play().map_err(|e| trf!("no se pudo iniciar el audio: {e}", e))?;
        Ok(AudioOutput { _stream: stream, sample_rate: rate, device_name, state, fallback })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LoopMode, PlaybackSettings, Player, Song};
    use parking_lot::Mutex;
    use std::time::{Duration, Instant};
    fn demo() -> Arc<Song> {
        Arc::new(Song { display_name: "Demo".into(), path: None, spc: spc_core::demo::demo_spc() })
    }
    fn stream() -> Arc<StreamState> {
        let s = Arc::new(StreamState::default());
        s.active.store(true, Ordering::Release);
        s
    }

    #[test]
    fn clock_detects_rate_mismatch_and_ignores_warmup() {
        let state = stream();
        let mut clock = OutputClock::default();
        let now = Instant::now();
        for i in 0..=700 {
            clock.observe(now + Duration::from_millis(10 * i), if i < 100 { 960 } else { 480 }, &state);
        }
        assert_eq!(state.measured_rate.load(Ordering::Relaxed), 48000);
        clock.observe(now + Duration::from_secs(12), 480, &state);
        assert_eq!(state.measured_rate.load(Ordering::Relaxed), 0);
        for i in 1300..=1900 {
            clock.observe(now + Duration::from_millis(10 * i), 441, &state);
        }
        assert_eq!(state.measured_rate.load(Ordering::Relaxed), 44100);
    }

    #[test]
    fn short_ui_access_keeps_pcm_continuous() {
        let settings = PlaybackSettings::default();
        let player = Arc::new(Mutex::new(Some(Player::new(demo(), settings.clone()))));
        let mut expected = Player::new(demo(), settings);
        let state = stream();
        let mut send = output_blocks(player.clone(), Default::default(), 48000, 2, state.clone());
        let mut actual = [0f32; 2048];
        let mut reference = [0f32; 2048];
        for _ in 0..58 {
            send(&mut actual);
            expected.render(&mut reference, 48000);
        }
        assert!(reference.iter().any(|s| s.abs() > 0.01));
        // An overlapping read used to discard all 1024 frames after a single failed try_lock.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let _guard = player.lock();
                tx.send(()).unwrap();
                std::thread::sleep(Duration::from_micros(250));
            });
            rx.recv().unwrap();
            send(&mut actual);
        });
        expected.render(&mut reference, 48000);
        eprintln!(
            "frames 1024 · dropped {} · differing samples {}",
            state.gaps.load(Ordering::Relaxed),
            actual.iter().zip(&reference).filter(|(l, r)| l != r).count()
        );
        assert!(actual == reference);
        for _ in 0..4 {
            send(&mut actual);
            expected.render(&mut reference, 48000);
            assert!(actual == reference);
        }
        assert_eq!(state.gaps.load(Ordering::Relaxed), 0);
        // A stalled owner must not cause the callback to wait forever.
        let _guard = player.lock();
        send(&mut actual);
        assert_eq!(state.gaps.load(Ordering::Relaxed), 1);
        assert!(actual.iter().all(|&s| s == 0.));
    }

    #[test]
    fn render_budget() {
        let sources = std::env::var_os("SPCDECK_BENCH_AUDIO").unwrap_or_default();
        let mut songs = vec![demo()];
        for file in sources.to_string_lossy().split(';').filter(|s| !s.is_empty()).map(std::path::PathBuf::from) {
            let spc = spc_core::SpcFile::parse(&std::fs::read(&file).unwrap()).unwrap();
            songs.push(Arc::new(Song { path: None, display_name: file.file_name().unwrap().to_string_lossy().into(), spc }));
        }
        for song in songs {
            for frames in [128, 1024] {
                let player =
                    Arc::new(Mutex::new(Some(Player::new(song.clone(), PlaybackSettings { loop_mode: LoopMode::Infinite, ..Default::default() }))));
                let state = stream();
                let mut send = output_blocks(player, Default::default(), 48000, 2, state.clone());
                let mut samples = vec![0f32; frames * 2];
                let mut us = Vec::new();
                for _ in 0..48000 * 10 / frames {
                    let t = Instant::now();
                    send(&mut samples);
                    us.push(t.elapsed().as_micros());
                }
                us.sort_unstable();
                let budget = frames as u128 * 1000000 / 48000;
                eprintln!(
                    "{} frames {frames} budget {budget} us · p50 {} p99 {} max {} over {}",
                    song.display_name,
                    us[us.len() / 2],
                    us[us.len() * 99 / 100],
                    us.last().unwrap(),
                    us.iter().filter(|t| **t > budget).count()
                );
            }
        }
    }
}
