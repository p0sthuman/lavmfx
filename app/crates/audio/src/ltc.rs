//! LTC out: a timecode signal on one channel of an audio output, on a stream
//! of its own (it's never in the mix, the recording or the FFT).

use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use lavmfx_core::timecode_out::{LtcStream, TcState};

/// Silent this long after opening: the first callbacks don't know the latency yet.
const SETTLE: Duration = Duration::from_millis(300);

/// What the audio thread plays.
#[derive(Clone, Copy, Default)]
struct Shared {
    tc: Option<TcState>,
    /// Linear peak level.
    level: f32,
}

pub struct LtcOutput {
    _stream: cpal::Stream,
    shared: Arc<Mutex<Shared>>,
    lost: Arc<AtomicBool>,
    pub device_name: String,
}

impl LtcOutput {
    /// Open exactly this device. A missing one is an error: the default
    /// output instead would put the signal on somebody's speakers. `buffer` =
    /// frames per callback; the device's default can be seconds long, and a
    /// Stop or jump would come out that late.
    pub fn open(device: &str, channel: u32, buffer: u32) -> Result<Self, String> {
        let dev = cpal::DeviceId::from_str(device)
            .ok()
            .and_then(|id| cpal::default_host().device_by_id(&id))
            .ok_or("the audio device isn't there")?;
        let def = dev.default_output_config().map_err(|e| e.to_string())?;
        let shared: Arc<Mutex<Shared>> = Arc::default();
        let lost = Arc::new(AtomicBool::new(false));
        let ch = channel.min(def.channels().saturating_sub(1) as u32) as usize;
        let open = |buffer_size| {
            let config = cpal::StreamConfig {
                buffer_size,
                ..def.config()
            };
            let (s, l) = (shared.clone(), lost.clone());
            match def.sample_format() {
                cpal::SampleFormat::F32 => build::<f32>(&dev, &config, ch, s, l),
                cpal::SampleFormat::I16 => build::<i16>(&dev, &config, ch, s, l),
                cpal::SampleFormat::I32 => build::<i32>(&dev, &config, ch, s, l),
                cpal::SampleFormat::U16 => build::<u16>(&dev, &config, ch, s, l),
                f => Err(format!("unsupported sample format {f:?}")),
            }
        };
        let stream = open(cpal::BufferSize::Fixed(buffer.max(64))).or_else(|e| {
            log::warn!("LTC output: buffer {buffer} refused ({e}), using the device default");
            open(cpal::BufferSize::Default)
        })?;
        stream.play().map_err(|e| e.to_string())?;
        let device_name = dev
            .description()
            .map_or_else(|_| dev.to_string(), |x| x.name().to_owned());
        log::info!("LTC output: {device_name}, channel {}", ch + 1);
        Ok(Self {
            _stream: stream,
            shared,
            lost,
            device_name,
        })
    }

    /// Once a frame: the timecode (None = silence) and the level.
    pub fn set(&self, tc: Option<TcState>, level: f32) {
        if let Ok(mut s) = self.shared.lock() {
            *s = Shared { tc, level };
        }
    }

    /// The device went away.
    pub fn lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }
}

fn build<T>(
    dev: &cpal::Device,
    config: &cpal::StreamConfig,
    channel: usize,
    shared: Arc<Mutex<Shared>>,
    lost: Arc<AtomicBool>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let channels = config.channels.max(1) as usize;
    let mut ltc = LtcStream::new(config.sample_rate);
    let mut mono: Vec<f32> = Vec::with_capacity(16384);
    let mut now = Shared::default();
    let mut opened: Option<Instant> = None;
    dev.build_output_stream::<T, _, _>(
        *config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            // Never blocks: a busy lock means the state of the last call.
            if let Ok(s) = shared.try_lock() {
                now = *s;
            }
            let ts = info.timestamp();
            let latency = ts.playback.duration_since(ts.callback);
            mono.resize(data.len() / channels, 0.0);
            let t = Instant::now();
            let settled = t.duration_since(*opened.get_or_insert(t)) >= SETTLE;
            let tc = now.tc.as_ref().filter(|_| settled);
            ltc.fill(&mut mono, tc, now.level, t + latency);
            for (frame, v) in data.chunks_exact_mut(channels).zip(&mono) {
                frame.fill(T::from_sample(0.0));
                frame[channel] = T::from_sample(v.clamp(-1.0, 1.0));
            }
        },
        move |e| {
            log::warn!("LTC output: {e}");
            lost.store(true, Ordering::Relaxed);
        },
        None,
    )
    .map_err(|e| e.to_string())
}
