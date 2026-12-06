//! SET PLANNER's playback: the set's mix, live, from any point.
//!
//! The mix is the renderer's own [`SetMix`], so what plays is what a render
//! writes. It runs on a thread of its own, a second or so ahead, into a ring
//! the device callback empties; the callback only copies, as the realtime
//! rules ask. The playhead is the frames the callback has actually handed to
//! the device, so it is where the music is, not where the mixing is.
//!
//! A change to the plan while it plays is a new player from the current
//! position: cheap enough, since opening a track is the most it costs.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::render::{RenderClip, RenderSettings, SetMix, SET_MIX_BLOCK};
use crate::sink::{CpalSink, Render, Sink, StreamWish};
use rubato::{Resampler, SincFixedIn};

use crate::{DeckError, Result};

/// How far ahead of the device the mix runs, in seconds.
const AHEAD_SEC: f64 = 2.0;
/// How much is mixed before the device starts, so it does not start dry.
const PREROLL_SEC: f64 = 0.4;
/// The rate the set is mixed at, whatever the device runs at. Most of a
/// library is 44.1 kHz, so its tracks are not even resampled; and the
/// stretcher, by far the dearest part, works on a quarter of the samples it
/// would at a 192 kHz device. The finished mix is resampled once, at the end.
pub const MIX_RATE: u32 = 44_100;
/// Mixed frames handed to the device-rate resampler at a time.
const RESAMPLE_CHUNK: usize = 1024;

/// Hands interleaved samples to the ring, waiting for room rather than
/// dropping any; gives up only when told to stop.
fn push(producer: &mut rtrb::Producer<f32>, samples: &[f32], stop: &AtomicBool) {
    let mut at = 0;
    while at < samples.len() {
        let room = producer.slots().min(samples.len() - at);
        if room == 0 {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        if let Ok(chunk) = producer.write_chunk_uninit(room) {
            chunk.fill_from_iter(samples[at..at + room].iter().copied());
        }
        at += room;
    }
}

/// The mix, at [`MIX_RATE`], to the device's rate.
struct ToDevice {
    resampler: SincFixedIn<f32>,
    pending: [Vec<f32>; 2],
    out: Vec<Vec<f32>>,
    interleaved: Vec<f32>,
}

impl ToDevice {
    fn new(device_rate: u32) -> Result<Option<Self>> {
        if device_rate == MIX_RATE {
            return Ok(None);
        }
        let resampler = SincFixedIn::<f32>::new(
            f64::from(device_rate) / f64::from(MIX_RATE),
            1.0,
            crate::decode::sinc_parameters(),
            RESAMPLE_CHUNK,
            2,
        )
        .map_err(|e| DeckError::Decode(e.to_string()))?;
        let max = resampler.output_frames_max();
        Ok(Some(Self {
            resampler,
            pending: [Vec::new(), Vec::new()],
            out: vec![vec![0.0; max]; 2],
            interleaved: Vec::with_capacity(max * 2),
        }))
    }

    /// Takes interleaved mix frames; `emit` gets device-rate interleaved
    /// samples as whole chunks are ready. `flush` pushes out the rest.
    fn feed(&mut self, samples: &[f32], flush: bool, mut emit: impl FnMut(&[f32])) {
        for frame in samples.chunks_exact(2) {
            self.pending[0].push(frame[0]);
            self.pending[1].push(frame[1]);
        }
        loop {
            let need = self.resampler.input_frames_next();
            let have = self.pending[0].len();
            let result = if have >= need {
                let input = [&self.pending[0][..need], &self.pending[1][..need]];
                self.resampler.process_into_buffer(&input, &mut self.out, None)
            } else if flush && have > 0 {
                let input = [&self.pending[0][..], &self.pending[1][..]];
                self.resampler.process_partial_into_buffer(Some(&input), &mut self.out, None)
            } else {
                return;
            };
            let Ok((used, made)) = result else { return };
            let used = used.min(have);
            self.pending[0].drain(..used);
            self.pending[1].drain(..used);
            self.interleaved.clear();
            for i in 0..made {
                self.interleaved.push(self.out[0][i]);
                self.interleaved.push(self.out[1][i]);
            }
            emit(&self.interleaved);
        }
    }
}

/// A set playing. Dropping it stops it.
pub struct SetPlayer {
    sink: CpalSink,
    stop: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    played: Arc<AtomicU64>,
    /// Frames the device asked for that the mix had not made yet: dropouts.
    starved: Arc<AtomicU64>,
    /// The slowest block, in microseconds, against the block's own length.
    slowest_us: Arc<AtomicU64>,
    rate: u32,
    start_sec: f64,
    total_sec: f64,
    thread: Option<JoinHandle<()>>,
}

impl SetPlayer {
    /// Starts `clips` playing `start_sec` into the set, on `device` (the
    /// system default when `None`). `settings.rate` is ignored: the mix runs
    /// at [`MIX_RATE`] and is resampled to whatever rate the device opened at.
    pub fn start(clips: Vec<RenderClip>, settings: &RenderSettings, start_sec: f64, device: Option<String>) -> Result<Self> {
        // Room for the fastest device rate; the mix fills it to AHEAD_SEC at the real one.
        let probe_rate = 192_000_usize;
        let capacity = (AHEAD_SEC * probe_rate as f64) as usize * 2 * 2;
        let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(capacity);
        let played = Arc::new(AtomicU64::new(0));
        let counted = Arc::clone(&played);
        let starved = Arc::new(AtomicU64::new(0));
        let short = Arc::clone(&starved);
        let render: Render = Box::new(move |out: &mut [f32]| {
            let avail = consumer.slots().min(out.len()) / 2 * 2;
            let mut copied = 0;
            if let Ok(chunk) = consumer.read_chunk(avail) {
                let (a, b) = chunk.as_slices();
                if let Some(into) = out.get_mut(..a.len()) {
                    into.copy_from_slice(a);
                }
                if let Some(into) = out.get_mut(a.len()..a.len() + b.len()) {
                    into.copy_from_slice(b);
                }
                copied = a.len() + b.len();
                chunk.commit_all();
            }
            if let Some(rest) = out.get_mut(copied..) {
                if !rest.is_empty() {
                    short.fetch_add((rest.len() / 2) as u64, Ordering::Relaxed);
                }
                rest.fill(0.0);
            }
            counted.fetch_add((copied / 2) as u64, Ordering::Relaxed);
        });
        let sink = CpalSink::open_with(render, device, StreamWish::default())?;
        let rate = sink.sample_rate();
        let mut mix = SetMix::new(clips, &RenderSettings { rate: MIX_RATE, ..*settings }, start_sec)?;
        let total_sec = mix.total_frames() as f64 / f64::from(MIX_RATE);
        let mut to_device = ToDevice::new(rate)?;
        // One block of mix, as device samples, with room to spare.
        let block_out = (SET_MIX_BLOCK as f64 * f64::from(rate) / f64::from(MIX_RATE)) as usize * 2 + RESAMPLE_CHUNK * 16;

        let stop = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let mixed = Arc::new(AtomicU64::new(0));
        let slowest_us = Arc::new(AtomicU64::new(0));
        let ahead = ((AHEAD_SEC * f64::from(rate)) as usize * 2).min(capacity);
        let thread = {
            let stop = Arc::clone(&stop);
            let finished = Arc::clone(&finished);
            let mixed = Arc::clone(&mixed);
            let slowest = Arc::clone(&slowest_us);
            std::thread::Builder::new()
                .name("set-player-mix".to_owned())
                .spawn(move || {
                    let mut buf = vec![0.0_f32; SET_MIX_BLOCK * 2];
                    while !stop.load(Ordering::Relaxed) {
                        let queued = capacity - producer.slots();
                        if queued + block_out > ahead {
                            std::thread::sleep(Duration::from_millis(4));
                            continue;
                        }
                        let began = Instant::now();
                        let n = match mix.next(&mut buf) {
                            Ok(n) => n,
                            Err(error) => {
                                tracing::warn!(%error, "set playback stopped");
                                0
                            }
                        };
                        if n == 0 {
                            if let Some(to_device) = to_device.as_mut() {
                                to_device.feed(&[], true, |out| push(&mut producer, out, &stop));
                            }
                            finished.store(true, Ordering::SeqCst);
                            break;
                        }
                        let samples = &buf[..n * 2];
                        match to_device.as_mut() {
                            Some(to_device) => to_device.feed(samples, false, |out| push(&mut producer, out, &stop)),
                            None => push(&mut producer, samples, &stop),
                        }
                        slowest.fetch_max(began.elapsed().as_micros() as u64, Ordering::Relaxed);
                        mixed.fetch_add(n as u64, Ordering::Relaxed);
                    }
                })
                .map_err(DeckError::Io)?
        };

        // A little in the ring first, or the opening is a stutter.
        let preroll = (PREROLL_SEC * f64::from(MIX_RATE)) as u64;
        let waited = Instant::now();
        while mixed.load(Ordering::Relaxed) < preroll
            && !finished.load(Ordering::Relaxed)
            && waited.elapsed() < Duration::from_millis(3000)
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        sink.start()?;
        starved.store(0, Ordering::Relaxed);
        Ok(Self { sink, stop, finished, played, starved, slowest_us, rate, start_sec, total_sec, thread: Some(thread) })
    }

    /// Where the music is, in seconds of the set.
    #[must_use]
    pub fn position_sec(&self) -> f64 {
        (self.start_sec + self.played.load(Ordering::Relaxed) as f64 / f64::from(self.rate)).min(self.total_sec)
    }

    /// The device's rate, which the mix runs at.
    #[must_use]
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Seconds of dropout so far: silence the device got because the mix was late.
    #[must_use]
    pub fn starved_sec(&self) -> f64 {
        self.starved.load(Ordering::Relaxed) as f64 / f64::from(self.rate)
    }

    /// The slowest block so far, in milliseconds (a block is about 85 ms of audio).
    #[must_use]
    pub fn slowest_block_ms(&self) -> f64 {
        self.slowest_us.load(Ordering::Relaxed) as f64 / 1000.0
    }

    /// The set has played to its end.
    #[must_use]
    pub fn ended(&self) -> bool {
        self.finished.load(Ordering::Relaxed) && self.position_sec() >= self.total_sec - 0.05
    }
}

impl Drop for SetPlayer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.sink.stop();
        tracing::info!(
            played_sec = self.played.load(Ordering::Relaxed) as f64 / f64::from(self.rate),
            dropout_sec = self.starved_sec(),
            slowest_block_ms = self.slowest_block_ms(),
            "set playback stopped"
        );
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
