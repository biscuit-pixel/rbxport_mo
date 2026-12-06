//! Renders a planned set to one stream: SET PLANNER's audio engine.
//!
//! Each clip is decoded from its file, stretched to the set's tempo and moved
//! to its new key by Rubber Band R3, faded along its curves, run through the
//! deck's own channel strip (trim, three-band EQ, fader) with its envelopes,
//! and summed. The sum goes through a master gain, the compressor and the
//! limiter, and out to a sink a block at a time — a two-hour set never sits in
//! memory.
//!
//! **Timing.** Rubber Band is fed its preferred start pad of silence and the
//! first `start_delay` frames it returns are dropped, which is what makes the
//! output line up with the input to the sample: a downbeat placed on a bar
//! comes out on that bar. The limiter's lookahead is taken off the front the
//! same way.
use std::path::PathBuf;

use crate::compressor::{Compressor, CompressorSettings};
use crate::decode::Streamer;
use crate::limiter::{Limiter, LimiterSettings};
use crate::mixer::{Band, Channel, ChannelSettings, Curve};
use crate::stretch::{Stretcher, Wsola};
use crate::{DeckError, Result};

/// Frames rendered at a time.
const BLOCK: usize = 4096;
/// Envelopes and the strip's settings are read this often, in frames; the
/// strip smooths between readings.
const CONTROL: usize = 256;

/// A value that moves over the set: points in seconds from the set's start,
/// joined by straight lines and held flat before the first and after the last.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Envelope {
    pub points: Vec<(f64, f32)>,
}

impl Envelope {
    #[must_use]
    pub fn constant(value: f32) -> Self {
        Self { points: vec![(0.0, value)] }
    }

    /// The value at `sec`, or `None` for an envelope with no points.
    #[must_use]
    pub fn at(&self, sec: f64) -> Option<f32> {
        let first = self.points.first()?;
        if sec <= first.0 {
            return Some(first.1);
        }
        for pair in self.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if sec <= b.0 {
                let span = b.0 - a.0;
                if span <= 0.0 {
                    return Some(b.1);
                }
                let t = ((sec - a.0) / span) as f32;
                return Some(a.1 + (b.1 - a.1) * t);
            }
        }
        self.points.last().map(|p| p.1)
    }
}

/// One track on the set.
#[derive(Debug, Clone)]
pub struct RenderClip {
    pub path: PathBuf,
    /// Where it starts in the set.
    pub start_sec: f64,
    /// The part of the track that plays, in the track's own time.
    pub from_sec: f64,
    pub to_sec: f64,
    /// Track time per set time: the set's tempo over the track's. 1.02 plays
    /// it two percent fast.
    pub ratio: f64,
    /// Key change, in semitones.
    pub semitones: f32,
    pub fade_in_sec: f64,
    pub fade_out_sec: f64,
    /// Shape of each fade, −1 to 1: 0 is a straight line, above bows up (it
    /// gets loud quickly, or stays loud late), below bows down.
    pub fade_in_curve: f32,
    pub fade_out_curve: f32,
    /// The clip's level, in dB.
    pub gain_db: f32,
    /// Fader, 0 to 1. Empty is fully up.
    pub volume: Envelope,
    /// EQ knobs, 0 to 1 with 0.5 flat. Empty is flat.
    pub low: Envelope,
    pub mid: Envelope,
    pub high: Envelope,
}

#[derive(Debug, Clone, Copy)]
pub struct RenderSettings {
    pub rate: u32,
    pub master_gain_db: f32,
    pub compressor: CompressorSettings,
    pub limiter: bool,
    pub ceiling_db: f32,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            rate: 44_100,
            master_gain_db: 0.0,
            compressor: CompressorSettings::default(),
            limiter: true,
            ceiling_db: -0.3,
        }
    }
}

/// Where rendered audio goes: interleaved stereo, a block at a time.
pub trait RenderSink {
    fn write(&mut self, interleaved: &[f32]) -> std::io::Result<()>;
}

#[derive(Debug, Clone, Default)]
pub struct RenderReport {
    pub frames: u64,
    pub rate: u32,
    /// The loudest sample written, 0 to 1.
    pub peak: f32,
    /// The most the compressor turned the set down, in dB.
    pub compression_db: f32,
    /// Clips that could not be played, by index, and why.
    pub skipped: Vec<(usize, String)>,
}

/// The gain a fade has reached `t` (0 to 1) of the way through: a quadratic
/// Bézier from (0, 0) to (1, 1) whose control point `curve` pulls towards the
/// top left (above 0) or the bottom right (below). SET PLANNER draws the same
/// curve, so what is drawn is what is heard.
#[must_use]
#[allow(clippy::many_single_char_names, reason = "the Bézier's own notation")]
pub fn fade_gain(t: f32, curve: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c = if curve.is_finite() { curve.clamp(-1.0, 1.0) } else { 0.0 };
    let cx = 0.5 - 0.5 * c;
    let cy = 0.5 + 0.5 * c;
    // x(u) = (1 - 2cx)u² + 2cx·u = t, solved for u in 0..1.
    let a = 1.0 - 2.0 * cx;
    let b = 2.0 * cx;
    let u = if a.abs() < 1e-6 {
        if b.abs() < 1e-6 { t } else { t / b }
    } else {
        (-b + (b * b + 4.0 * a * t).max(0.0).sqrt()) / (2.0 * a)
    }
    .clamp(0.0, 1.0);
    ((1.0 - 2.0 * cy) * u * u + 2.0 * cy * u).clamp(0.0, 1.0)
}

fn db(v: f32) -> f32 {
    10.0_f32.powf(v / 20.0)
}

fn frames(sec: f64, rate: u32) -> u64 {
    (sec.max(0.0) * f64::from(rate)).round() as u64
}

/// One clip while it plays.
struct Voice {
    index: usize,
    start: u64,
    len: u64,
    produced: u64,
    stream: Streamer,
    input_left: u64,
    stretcher: Option<Box<dyn Stretcher>>,
    pad_left: usize,
    discard: usize,
    input: Vec<f32>,
    input_have: usize,
    input_at: usize,
    scratch: Vec<f32>,
    zeros: Vec<f32>,
    channel: Channel,
    strip: ChannelSettings,
    fade_in: u64,
    fade_out: u64,
    gain: f32,
    /// This block's audio, before it is summed: `count` frames, `offset` into the block.
    out: Vec<f32>,
    offset: usize,
    count: usize,
}

impl Voice {
    /// Opens a clip `skip` frames of set time into it: playback started in
    /// the middle of a track begins there, not at its start.
    fn open(index: usize, clip: &RenderClip, rate: u32, skip: u64) -> Result<Self> {
        let mut stream = Streamer::open(&clip.path, rate)?;
        let from = frames(clip.from_sec, rate);
        let to = frames(clip.to_sec, rate).max(from);
        let ratio = if clip.ratio.is_finite() && clip.ratio > 0.0 { clip.ratio } else { 1.0 };
        let len = ((to - from) as f64 / ratio).round() as u64;
        let skip = skip.min(len);
        let first = (from + (skip as f64 * ratio).round() as u64).min(to);
        stream.seek(first)?;
        let input_frames = to - first;
        let (stretcher, pad_left, discard) = stretcher_for(rate, ratio, clip.semitones);
        Ok(Self {
            index,
            start: frames(clip.start_sec, rate),
            len,
            produced: skip,
            stream,
            input_left: input_frames,
            stretcher,
            pad_left,
            discard,
            input: vec![0.0; BLOCK * 2],
            input_have: 0,
            input_at: 0,
            scratch: vec![0.0; BLOCK * 2],
            zeros: vec![0.0; BLOCK * 2],
            channel: Channel::new(rate),
            strip: ChannelSettings::default(),
            fade_in: frames(clip.fade_in_sec, rate).min(len),
            fade_out: frames(clip.fade_out_sec, rate).min(len),
            gain: db(clip.gain_db.clamp(-60.0, 12.0)),
            out: vec![0.0; BLOCK * 2],
            offset: 0,
            count: 0,
        })
    }

    /// Reads up to `max` frames of the clip's part of the track into `input`.
    fn refill(&mut self, max: usize) -> Result<()> {
        if self.input_at < self.input_have || self.input_left == 0 {
            return Ok(());
        }
        let want = max.min(BLOCK).min(usize::try_from(self.input_left).unwrap_or(BLOCK)).max(1);
        let got = self.stream.fill(&mut self.input[..want * 2])?;
        if got == 0 {
            // The file ended before the clip did: the rest is silence.
            self.input_left = 0;
        } else {
            self.input_left -= got as u64;
        }
        self.input_have = got;
        self.input_at = 0;
        Ok(())
    }

    /// Fills `out` (interleaved, `out.len() / 2` frames) with the clip's next
    /// stretched audio, before fades and the strip.
    fn pull(&mut self, out: &mut [f32]) -> Result<()> {
        let wanted = out.len() / 2;
        let Some(stretcher) = self.stretcher.as_mut() else {
            // At the track's own tempo and key, straight through.
            let mut done = 0;
            while done < wanted {
                self.refill(wanted - done)?;
                let have = self.input_have - self.input_at;
                if have == 0 {
                    out[done * 2..].fill(0.0);
                    break;
                }
                let take = have.min(wanted - done);
                out[done * 2..(done + take) * 2]
                    .copy_from_slice(&self.input[self.input_at * 2..(self.input_at + take) * 2]);
                self.input_at += take;
                done += take;
            }
            return Ok(());
        };
        let mut done = 0;
        let mut idle = 0;
        while done < wanted {
            let room = (wanted - done).min(BLOCK);
            let got = stretcher.pull(&mut self.scratch[..room * 2]);
            if got > 0 {
                idle = 0;
                let skip = self.discard.min(got);
                self.discard -= skip;
                let keep = got - skip;
                out[done * 2..(done + keep) * 2].copy_from_slice(&self.scratch[skip * 2..got * 2]);
                done += keep;
                continue;
            }
            idle += 1;
            if idle > 64 {
                // A stretcher that neither takes nor gives: finish in silence
                // rather than spin.
                out[done * 2..].fill(0.0);
                break;
            }
            let wants = stretcher.wants().clamp(1, BLOCK);
            if self.pad_left > 0 {
                let n = self.pad_left.min(wants);
                let taken = stretcher.feed(&self.zeros[..n * 2]);
                self.pad_left -= taken;
                continue;
            }
            // `refill` can't run while `stretcher` borrows self, so read here.
            if self.input_at >= self.input_have && self.input_left > 0 {
                let want = wants.min(usize::try_from(self.input_left).unwrap_or(BLOCK));
                let got_in = self.stream.fill(&mut self.input[..want * 2])?;
                if got_in == 0 {
                    self.input_left = 0;
                } else {
                    self.input_left -= got_in as u64;
                }
                self.input_have = got_in;
                self.input_at = 0;
            }
            if self.input_at < self.input_have {
                let n = (self.input_have - self.input_at).min(wants);
                let taken = stretcher.feed(&self.input[self.input_at * 2..(self.input_at + n) * 2]);
                self.input_at += taken;
            } else {
                // Past the clip's end: silence pushes the last of it out.
                stretcher.feed(&self.zeros[..wants * 2]);
            }
        }
        Ok(())
    }
}

/// Rubber Band at this ratio and key, with its start pad and delay; `None` at
/// the track's own tempo and key, which needs no stretcher at all.
fn stretcher_for(rate: u32, ratio: f64, semitones: f32) -> (Option<Box<dyn Stretcher>>, usize, usize) {
    let shift = if semitones.is_finite() { semitones.clamp(-12.0, 12.0) } else { 0.0 };
    if (ratio - 1.0).abs() < 1e-9 && shift == 0.0 {
        return (None, 0, 0);
    }
    #[cfg(feature = "rubberband")]
    if let Some(mut rb) = crate::RubberBand::new(rate) {
        rb.set_ratio(ratio as f32);
        rb.set_pitch_scale(2.0_f32.powf(shift / 12.0));
        let (pad, delay) = (rb.start_pad(), rb.start_delay());
        return (Some(Box::new(rb)), pad, delay);
    }
    // Without Rubber Band: tempo only, a few milliseconds late.
    let mut wsola = Wsola::new(rate);
    wsola.set_ratio(ratio as f32);
    (Some(Box::new(wsola)), 0, 0)
}

/// One track's share of a block, into its own buffer: stretched, faded and
/// through its strip. Sets `offset` and `count` (zero when it is silent here);
/// `produced` moves on when the block is summed. An error is the reason the
/// track has to stop.
fn render_voice(voice: &mut Voice, clip: &RenderClip, at: u64, n: usize, rate: u32) -> Option<String> {
    voice.count = 0;
    let Ok(offset) = usize::try_from(voice.start.saturating_sub(at)) else { return None };
    if offset >= n || voice.produced >= voice.len {
        return None;
    }
    let count = (n - offset).min(usize::try_from(voice.len - voice.produced).unwrap_or(n));
    voice.offset = offset;
    let mut buf = std::mem::take(&mut voice.out);
    let result = voice.pull(&mut buf[..count * 2]);
    let frames = &mut buf[..count * 2];
    if let Err(e) = result {
        voice.out = buf;
        return Some(e.to_string());
    }
    // Fades, by frame; the strip, a control period at a time.
    for (k, frame) in frames.chunks_exact_mut(2).enumerate() {
        let p = voice.produced + k as u64;
        let mut g = voice.gain;
        if voice.fade_in > 0 && p < voice.fade_in {
            g *= fade_gain(p as f32 / voice.fade_in as f32, clip.fade_in_curve);
        }
        let left = voice.len - p;
        if voice.fade_out > 0 && left <= voice.fade_out {
            g *= fade_gain(left as f32 / voice.fade_out as f32, clip.fade_out_curve);
        }
        frame[0] *= g;
        frame[1] *= g;
    }
    // The strip's crossover is an all-pass: it moves transients by a few
    // milliseconds even with every knob flat. Only clips with EQ moves go
    // through it; the rest keep their beats to the frame.
    let has_eq = !(clip.low.points.is_empty() && clip.mid.points.is_empty() && clip.high.points.is_empty());
    for (c, chunk) in frames.chunks_mut(CONTROL * 2).enumerate() {
        let first = at + (offset + c * CONTROL) as u64;
        let sec = first as f64 / f64::from(rate);
        let len = chunk.len() / 2;
        let end = (first + len as u64) as f64 / f64::from(rate);
        if has_eq {
            voice.strip.set_band(Band::Low, clip.low.at(sec).unwrap_or(0.5).clamp(0.0, 1.0));
            voice.strip.set_band(Band::Mid, clip.mid.at(sec).unwrap_or(0.5).clamp(0.0, 1.0));
            voice.strip.set_band(Band::High, clip.high.at(sec).unwrap_or(0.5).clamp(0.0, 1.0));
            let fader = clip.volume.at(sec).unwrap_or(1.0).clamp(0.0, 1.0);
            voice.channel.process(chunk, &voice.strip, Curve::Eq, fader);
        } else if !clip.volume.points.is_empty() {
            let a = clip.volume.at(sec).unwrap_or(1.0).clamp(0.0, 1.0);
            let b = clip.volume.at(end).unwrap_or(1.0).clamp(0.0, 1.0);
            for (k, frame) in chunk.chunks_exact_mut(2).enumerate() {
                let g = a + (b - a) * (k as f32 / len as f32);
                frame[0] *= g;
                frame[1] *= g;
            }
        }
    }
    voice.out = buf;
    voice.count = count;
    None
}

/// The set's mix, a block at a time, from any point: what the file render
/// writes out and what SET PLANNER's playback plays live.
pub struct SetMix {
    clips: Vec<RenderClip>,
    spans: Vec<(u64, u64)>,
    rate: u32,
    voices: Vec<Voice>,
    opened: Vec<bool>,
    mix: Vec<f32>,
    compressor: Compressor,
    limiter: Limiter,
    limits: LimiterSettings,
    use_limiter: bool,
    master: f32,
    /// Output still to throw away: the limiter's lookahead.
    to_drop: u64,
    /// Where the mix is, in frames of the set, ahead of the output by the lookahead.
    at: u64,
    end: u64,
    first: u64,
    latency: u64,
    report: RenderReport,
}

impl SetMix {
    /// The mix of `clips`, starting `start_sec` into the set.
    pub fn new(clips: Vec<RenderClip>, settings: &RenderSettings, start_sec: f64) -> Result<Self> {
        let rate = settings.rate.clamp(8_000, 192_000);
        let spans: Vec<(u64, u64)> = clips
            .iter()
            .map(|c| {
                let start = frames(c.start_sec, rate);
                let ratio = if c.ratio.is_finite() && c.ratio > 0.0 { c.ratio } else { 1.0 };
                let input = frames(c.to_sec, rate).saturating_sub(frames(c.from_sec, rate));
                (start, start + (input as f64 / ratio).round() as u64)
            })
            .collect();
        let total = spans.iter().map(|s| s.1).max().unwrap_or(0);
        if total == 0 {
            return Err(DeckError::Decode("there is nothing on the timeline to render".to_owned()));
        }
        let limiter = Limiter::new(rate);
        let limits = LimiterSettings::default();
        limits.set_enabled(settings.limiter);
        limits.set_input_gain_db(0.0);
        limits.set_ceiling_db(settings.ceiling_db);
        let latency = if settings.limiter { limiter.latency_frames() as u64 } else { 0 };
        let first = frames(start_sec, rate).min(total);
        let opened = vec![false; clips.len()];
        Ok(Self {
            clips,
            spans,
            rate,
            voices: Vec::new(),
            opened,
            mix: vec![0.0; BLOCK * 2],
            compressor: Compressor::new(rate, settings.compressor),
            limiter,
            limits,
            use_limiter: settings.limiter,
            master: db(settings.master_gain_db.clamp(-24.0, 24.0)),
            to_drop: latency,
            at: first,
            end: total + latency,
            first,
            latency,
            report: RenderReport { rate, ..RenderReport::default() },
        })
    }

    #[must_use]
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// The set's length in frames.
    #[must_use]
    pub fn total_frames(&self) -> u64 {
        self.end - self.latency
    }

    /// How far through the work it is, 0 to 1, from where it started.
    #[must_use]
    pub fn progress(&self) -> f64 {
        let span = self.end.saturating_sub(self.first).max(1);
        (self.at.saturating_sub(self.first)) as f64 / span as f64
    }

    /// What has happened so far: peak, compression, skipped clips.
    #[must_use]
    pub fn report(&self) -> RenderReport {
        let mut report = self.report.clone();
        report.compression_db = self.compressor.deepest_reduction_db();
        report
    }

    /// Fills `out` (interleaved stereo, at least [`SET_MIX_BLOCK`] frames)
    /// with the next stretch of the set. Returns the frames written; 0 means
    /// the set is over.
    pub fn next(&mut self, out: &mut [f32]) -> Result<usize> {
        loop {
            if self.at >= self.end {
                return Ok(0);
            }
            let written = self.block(out);
            if written > 0 {
                return Ok(written);
            }
        }
    }

    /// One block of the mix into `out`; can write nothing while the
    /// lookahead is still being dropped.
    fn block(&mut self, out: &mut [f32]) -> usize {
        let rate = self.rate;
        let at = self.at;
        let n = usize::try_from((self.end - at).min(BLOCK as u64)).unwrap_or(BLOCK).min(out.len() / 2);
        let block_end = at + n as u64;
        self.mix[..n * 2].fill(0.0);

        // Open clips that sound in this block, partway in if they started before it.
        for (i, (start, stop)) in self.spans.iter().enumerate() {
            if !self.opened[i] && *start < block_end && *stop > at {
                self.opened[i] = true;
                match Voice::open(i, &self.clips[i], rate, at.saturating_sub(*start)) {
                    Ok(v) => self.voices.push(v),
                    Err(e) => self.report.skipped.push((i, e.to_string())),
                }
            }
        }

        // Each track renders on a core of its own: Rubber Band R3 costs about
        // a fifth of a core per track, and one after another four of them
        // barely keep up with real time. They meet again only to be summed.
        let clips = &self.clips;
        let errors: Vec<Option<String>> = if self.voices.len() > 1 {
            std::thread::scope(|scope| {
                let handles: Vec<_> = self
                    .voices
                    .iter_mut()
                    .map(|voice| scope.spawn(move || render_voice(voice, &clips[voice.index], at, n, rate)))
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().unwrap_or_else(|_| Some("the track's mixer stopped".to_owned())))
                    .collect()
            })
        } else {
            self.voices.iter_mut().map(|voice| render_voice(voice, &clips[voice.index], at, n, rate)).collect()
        };
        for (voice, error) in self.voices.iter_mut().zip(errors) {
            if let Some(error) = error {
                self.report.skipped.push((voice.index, error));
                voice.produced = voice.len;
                continue;
            }
            let (offset, count) = (voice.offset, voice.count);
            for (m, s) in self.mix[offset * 2..(offset + count) * 2].iter_mut().zip(voice.out.iter()) {
                *m += *s;
            }
            voice.produced += count as u64;
        }
        self.voices.retain(|v| v.produced < v.len);

        let mixed = &mut self.mix[..n * 2];
        for s in mixed.iter_mut() {
            *s *= self.master;
        }
        self.compressor.process(mixed);
        if self.use_limiter {
            // Its lookahead delays even when off, so off means not called.
            self.limiter.process(mixed, &self.limits);
        }
        let skip = usize::try_from(self.to_drop.min(n as u64)).unwrap_or(n);
        self.to_drop -= skip as u64;
        let kept = n - skip;
        for (o, s) in out[..kept * 2].iter_mut().zip(mixed[skip * 2..].iter()) {
            *o = s.clamp(-1.0, 1.0);
            self.report.peak = self.report.peak.max(o.abs());
        }
        self.report.frames += kept as u64;
        self.at = block_end;
        kept
    }
}

/// The frames [`SetMix::next`] works in, and the least it must be given room for.
pub const SET_MIX_BLOCK: usize = BLOCK;

/// Renders `clips` with `settings` into `sink`. `progress` hears the fraction
/// done after every block and stops the render by returning false.
pub fn render(
    clips: &[RenderClip],
    settings: &RenderSettings,
    sink: &mut dyn RenderSink,
    progress: &mut dyn FnMut(f64) -> bool,
) -> Result<RenderReport> {
    let mut mix = SetMix::new(clips.to_vec(), settings, 0.0)?;
    let mut buf = vec![0.0_f32; BLOCK * 2];
    loop {
        let n = mix.next(&mut buf)?;
        if n == 0 {
            break;
        }
        sink.write(&buf[..n * 2])?;
        if !progress(mix.progress()) {
            return Err(DeckError::Cancelled);
        }
    }
    Ok(mix.report())
}
#[cfg(test)]
#[allow(
    clippy::float_cmp,
    clippy::expect_used,
    clippy::cast_possible_wrap,
    reason = "tests: exact values are the point, and a failed fixture should panic"
)]
mod tests {
    use super::*;

    #[test]
    fn fades_run_from_silence_to_full_whatever_the_curve() {
        for curve in [-1.0, -0.4, 0.0, 0.5, 1.0] {
            assert!(fade_gain(0.0, curve).abs() < 1e-5);
            assert!((fade_gain(1.0, curve) - 1.0).abs() < 1e-5);
            let mut last = 0.0;
            for i in 0..=100 {
                let g = fade_gain(i as f32 / 100.0, curve);
                assert!(g + 1e-5 >= last, "curve {curve} not rising at {i}");
                last = g;
            }
        }
        assert!((fade_gain(0.5, 0.0) - 0.5).abs() < 1e-5);
        assert!(fade_gain(0.5, 1.0) > 0.7);
        assert!(fade_gain(0.5, -1.0) < 0.3);
    }

    #[test]
    fn envelopes_join_their_points_with_lines() {
        let e = Envelope { points: vec![(1.0, 0.0), (3.0, 1.0)] };
        assert_eq!(e.at(0.0), Some(0.0));
        assert_eq!(e.at(2.0), Some(0.5));
        assert_eq!(e.at(9.0), Some(1.0));
        assert_eq!(Envelope::default().at(1.0), None);
    }

    struct Collect(Vec<f32>);
    impl RenderSink for Collect {
        fn write(&mut self, interleaved: &[f32]) -> std::io::Result<()> {
            self.0.extend_from_slice(interleaved);
            Ok(())
        }
    }

    /// A WAV of clicks, one every `beat` frames, `frames` long.
    fn clicks(dir: &std::path::Path, beat: usize, frames: usize) -> PathBuf {
        let path = dir.join("clicks.wav");
        let mut data = Vec::new();
        for i in 0..frames {
            let v: i16 = if i % beat < 8 { 20_000 } else { 0 };
            data.extend_from_slice(&v.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&44_100u32.to_le_bytes());
        wav.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);
        std::fs::write(&path, wav).expect("write the fixture");
        path
    }

    fn clip(path: PathBuf, start: f64, ratio: f64) -> RenderClip {
        RenderClip {
            path,
            start_sec: start,
            from_sec: 0.0,
            to_sec: 4.0,
            ratio,
            semitones: 0.0,
            fade_in_sec: 0.0,
            fade_out_sec: 0.0,
            fade_in_curve: 0.0,
            fade_out_curve: 0.0,
            gain_db: 0.0,
            volume: Envelope::default(),
            low: Envelope::default(),
            mid: Envelope::default(),
            high: Envelope::default(),
        }
    }

    fn quiet() -> RenderSettings {
        RenderSettings {
            compressor: CompressorSettings { enabled: false, ..CompressorSettings::default() },
            limiter: false,
            ..RenderSettings::default()
        }
    }

    /// Frames of the first click at or after `from`.
    fn first_click(out: &[f32], from: usize) -> Option<usize> {
        out.chunks_exact(2).skip(from).position(|f| f[0].abs() > 0.2).map(|p| p + from)
    }

    #[test]
    fn a_clip_plays_where_it_was_placed_to_the_frame() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = clicks(dir.path(), 22_050, 44_100 * 4);
        let mut sink = Collect(Vec::new());
        let report = render(&[clip(path, 1.0, 1.0)], &quiet(), &mut sink, &mut |_| true).expect("render");
        assert_eq!(report.frames, 44_100 * 5);
        assert_eq!(first_click(&sink.0, 0), Some(44_100));
        assert_eq!(first_click(&sink.0, 44_100 + 100), Some(44_100 + 22_050));
    }

    #[cfg(feature = "rubberband")]
    #[test]
    fn a_stretched_clip_keeps_its_beats_on_time() {
        let dir = tempfile::tempdir().expect("temp dir");
        // Clicks every half second, played 25 % fast: every 0.4 s.
        let path = clicks(dir.path(), 22_050, 44_100 * 4);
        let mut sink = Collect(Vec::new());
        let report = render(&[clip(path, 0.5, 1.25)], &quiet(), &mut sink, &mut |_| true).expect("render");
        assert_eq!(report.frames, 22_050 + (44_100.0 * 4.0 / 1.25) as u64);
        let first = first_click(&sink.0, 0).expect("a click");
        let second = first_click(&sink.0, first + 2_000).expect("another click");
        // Within 3 ms of where they belong.
        assert!((first as i64 - 22_050).abs() < 140, "first click at {first}");
        assert!((second as i64 - (22_050 + 17_640)).abs() < 140, "second click at {second}");
    }

    #[test]
    fn a_fade_in_starts_silent_and_the_render_can_be_stopped() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = clicks(dir.path(), 4_410, 44_100 * 4);
        let mut faded = clip(path.clone(), 0.0, 1.0);
        faded.fade_in_sec = 2.0;
        let mut sink = Collect(Vec::new());
        render(&[faded], &quiet(), &mut sink, &mut |_| true).expect("render");
        let early = sink.0[..2_000].iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        let later = sink.0[44_100 * 6..44_100 * 6 + 20_000].iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!(early < 0.05 && later > 0.5, "early {early}, later {later}");

        let stopped = render(&[clip(path, 0.0, 1.0)], &quiet(), &mut Collect(Vec::new()), &mut |_| false);
        assert!(matches!(stopped, Err(DeckError::Cancelled)));
    }

    #[test]
    fn a_mix_started_partway_picks_up_mid_track_on_the_beat() {
        let dir = tempfile::tempdir().expect("temp dir");
        // Clicks every half second; the clip starts at 1 s of the set.
        let path = clicks(dir.path(), 22_050, 44_100 * 4);
        let mut mix = SetMix::new(vec![clip(path, 1.0, 1.0)], &quiet(), 2.25).expect("mix");
        let mut out = Vec::new();
        let mut buf = vec![0.0_f32; SET_MIX_BLOCK * 2];
        loop {
            let n = mix.next(&mut buf).expect("block");
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n * 2]);
        }
        // 2.25 s into the set is 1.25 s into the track: the next click is at
        // 1.5 s of the track, a quarter of a second in.
        assert_eq!(out.len() / 2, 44_100 * 5 - (44_100 * 9 / 4));
        assert_eq!(first_click(&out, 0), Some(11_025));
    }

    #[test]
    fn a_missing_file_is_skipped_and_the_rest_plays() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = clicks(dir.path(), 22_050, 44_100 * 4);
        let clips = [clip(dir.path().join("gone.wav"), 0.0, 1.0), clip(path, 0.0, 1.0)];
        let mut sink = Collect(Vec::new());
        let report = render(&clips, &quiet(), &mut sink, &mut |_| true).expect("render");
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(first_click(&sink.0, 0), Some(0));
    }
}
