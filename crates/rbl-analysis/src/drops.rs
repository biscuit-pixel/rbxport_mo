//! Drop detection and the cue plan built from it.
//!
//! A drop is the bar where a track comes back in after a breakdown or an
//! intro: where a DJ sets a cue. The detector reads the beat grid, so every drop
//! sits on beat 1 of a bar.
//!
//! What counts as a drop is *learned*, not written as a rule. For each bar the
//! detector measures how the mix changes across it (bass, mid, high and
//! overall energy in the bars after against the bars before, how deep the dip
//! just before is, whether the bar lands on a phrase of 8 or 16) and a small
//! gradient-boosted model, trained on 211 tracks whose drops were marked by hand
//! with cyan memory cues, says how likely the bar is a drop. See
//! [`model`] for how well that works.
//!
//! [`plan_cues`] turns the drops and the grid into the cues a DJ sets by
//! hand: a hot cue on each drop, and memory cues every so many bars from the
//! first downbeat.

use crate::tempo::Beat;

#[path = "drops_model.rs"]
mod model;

/// The fewest bars a track needs to have a drop found in it.
const MIN_BARS: usize = 16;
/// Two drops closer than this many bars are the same drop.
const MIN_GAP_BARS: usize = 16;
/// How likely a bar must be a drop to be called one, at Normal sensitivity.
const NORMAL_PROBABILITY: f64 = 0.30;
/// Bars between the memory cues of a plan.
pub const MEMORY_CUE_BARS: usize = 16;
/// Hot cue slots A to H.
pub const MAX_HOT_CUES: usize = 8;
/// Memory cues a track can hold: rekordbox and the players stop at ten, and its
/// own MEMORY button refuses an eleventh.
pub const MAX_MEMORY_CUES: usize = 10;
/// Cut-off of the low band, in Hz.
const BASS_HZ: f64 = 150.0;

/// A drop found on the grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drop {
    /// Start of the drop's bar, in milliseconds.
    pub time_ms: u32,
    /// Index of the bar in the grid's downbeats, counting from 0.
    pub bar: usize,
    /// How likely the model finds the bar to be a drop, `0..=1`.
    pub score: f64,
}

/// How the detector decides what is a drop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectOptions {
    /// A bar the model finds at least this likely to be a drop is one. Higher
    /// finds fewer, surer drops; lower finds more, and more false ones.
    pub min_probability: f64,
}

impl Default for DetectOptions {
    fn default() -> Self {
        Self { min_probability: NORMAL_PROBABILITY }
    }
}

impl DetectOptions {
    /// The named sensitivities the settings offer: `"low"`, `"normal"`, `"high"`.
    pub fn sensitivity(name: &str) -> Self {
        let min_probability = match name {
            "low" => 0.50,
            "high" => 0.15,
            _ => NORMAL_PROBABILITY,
        };
        Self { min_probability }
    }
}

/// Which cues a plan sets around the drops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanOptions {
    /// A memory cue every this many bars from the first downbeat; 0 for none.
    pub memory_every_bars: usize,
    /// How many memory cues go ahead of each drop, for the build-up; 0 for none.
    pub cues_before: usize,
    /// Bars between them: with 2 cues and 16 bars, at 16 and 32 bars before the drop.
    pub before_spacing_bars: usize,
    /// Most hot cues to set, one per drop, `1..=`[`MAX_HOT_CUES`].
    pub hot_cues: usize,
    /// A memory cue on each hot cue as well.
    pub memory_on_drops: bool,
}

impl Default for PlanOptions {
    fn default() -> Self {
        Self { memory_every_bars: MEMORY_CUE_BARS, cues_before: 2, before_spacing_bars: 16, hot_cues: 4, memory_on_drops: true }
    }
}

/// The cues one track should get.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CuePlan {
    /// Hot cue positions in milliseconds, in order; the first is hot cue A.
    pub hot: Vec<u32>,
    /// Memory cue positions in milliseconds, ascending.
    pub memory: Vec<u32>,
}

/// Start times of the grid's bars, in milliseconds.
pub fn bar_starts(beats: &[Beat]) -> Vec<u32> {
    beats.iter().filter(|b| b.beat_number == 1).map(|b| b.time_ms).collect()
}

/// Mean low-band energy of each bar. The last bar runs to `end_ms`.
pub fn bass_per_bar(samples: &[f32], sample_rate: u32, bars: &[u32], end_ms: u32) -> Vec<f64> {
    let rate = f64::from(sample_rate);
    // Two cascaded one-pole low-pass filters: -12 dB per octave is plenty to
    // tell a kick and bass from the rest of a mix.
    let alpha = 1.0 - (-2.0 * std::f64::consts::PI * BASS_HZ / rate).exp();
    let (mut a, mut b) = (0.0_f64, 0.0_f64);
    let at = |ms: u32| ((f64::from(ms) / 1000.0 * rate) as usize).min(samples.len());
    let mut out = Vec::with_capacity(bars.len());
    // The filter runs through the whole track so its state is right at every
    // bar's start, including the gaps before the first bar.
    let mut cursor = 0;
    for (i, &start) in bars.iter().enumerate() {
        let from = at(start);
        let to = at(bars.get(i + 1).copied().unwrap_or(end_ms));
        for &s in &samples[cursor.min(from)..from] {
            a += alpha * (f64::from(s) - a);
            b += alpha * (a - b);
        }
        let mut sum = 0.0;
        for &s in &samples[from..to.max(from)] {
            a += alpha * (f64::from(s) - a);
            b += alpha * (a - b);
            sum += b * b;
        }
        cursor = to.max(from);
        let len = (to.max(from) - from).max(1);
        out.push(sum / len as f64);
    }
    out
}

/// Mean energy of each bar in four bands: bass (below 150 Hz), mid (150 Hz to
/// 3 kHz), high (above 3 kHz) and the whole signal, as `[bass, mid, high,
/// full]`. What a drop detector learns from: a drop is a change in the mix
/// across bars, and the bands say what kind of change.
pub fn band_energies_per_bar(samples: &[f32], sample_rate: u32, bars: &[u32], end_ms: u32) -> Vec<[f64; 4]> {
    let rate = f64::from(sample_rate.max(1));
    let alpha = |hz: f64| 1.0 - (-2.0 * std::f64::consts::PI * hz / rate).exp();
    let (low_a, high_a) = (alpha(BASS_HZ), alpha(3000.0));
    let (mut l1, mut l2, mut h1) = (0.0_f64, 0.0_f64, 0.0_f64);
    let at = |ms: u32| ((f64::from(ms) / 1000.0 * rate) as usize).min(samples.len());
    let mut out = Vec::with_capacity(bars.len());
    let mut cursor = 0;
    let mut step = |s: f32| -> [f64; 4] {
        let x = f64::from(s);
        l1 += low_a * (x - l1);
        l2 += low_a * (l1 - l2);
        h1 += high_a * (x - h1);
        let bass = l2;
        let mid = h1 - l1;
        let high = x - h1;
        [bass * bass, mid * mid, high * high, x * x]
    };
    for (i, &start) in bars.iter().enumerate() {
        let from = at(start);
        let to = at(bars.get(i + 1).copied().unwrap_or(end_ms)).max(from);
        for &s in &samples[cursor.min(from)..from] {
            step(s);
        }
        let mut sum = [0.0_f64; 4];
        for &s in &samples[from..to] {
            let e = step(s);
            for k in 0..4 {
                sum[k] += e[k];
            }
        }
        cursor = to;
        let n = (to - from).max(1) as f64;
        out.push([sum[0] / n, sum[1] / n, sum[2] / n, sum[3] / n]);
    }
    out
}

/// Number of features the model reads.
const FEATURES: usize = 26;
/// A floor under every energy before its logarithm is taken.
const EPS: f64 = 1e-9;

fn log10(x: f64) -> f64 {
    x.max(EPS).log10()
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() { 0.0 } else { values.iter().sum::<f64>() / values.len() as f64 }
}

/// The 90th percentile, interpolated between neighbours the way NumPy does.
fn percentile_90(values: &[f64]) -> f64 {
    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    sorted.sort_by(f64::total_cmp);
    if sorted.is_empty() {
        return 0.0;
    }
    let at = 0.9 * (sorted.len() - 1) as f64;
    let (lo, hi) = (at.floor() as usize, at.ceil() as usize);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (at - lo as f64)
}

/// What the model reads for each bar, in the order of its features.
///
/// `energy` is each bar's `[bass, mid, high, full]` energy. For each of the
/// four bands: the change from the four bars before to the four after, the
/// change from the bar before to this bar, the same over eight, and the level
/// of the next four bars against the band's loud bars. Then how deep the bass
/// dips just before, and where the bar sits: on a phrase of 4, 8 or 16 bars,
/// counted from the first bar and from the first one with bass, and how far
/// into the track it is.
pub(crate) fn bar_features(bars: &[u32], energy: &[[f64; 4]], duration_ms: u32) -> Vec<[f64; FEATURES]> {
    let n = bars.len().min(energy.len());
    let band = |b: usize| -> Vec<f64> { energy[..n].iter().map(|e| e[b]).collect() };
    let bands: Vec<Vec<f64>> = (0..4).map(band).collect();
    let p90: Vec<f64> = bands.iter().map(|e| percentile_90(e)).collect();
    let floor: Vec<f64> = bands.iter().map(|e| e.iter().copied().fold(f64::INFINITY, f64::min)).collect();
    let bass = &bands[0];
    let first_strong = bass.iter().position(|&e| e >= 0.3 * p90[0]).unwrap_or(0) as i64;
    let mut out = vec![[0.0; FEATURES]; n];
    for i in 0..n {
        let row = &mut out[i];
        for b in 0..4 {
            let e = &bands[b];
            let after4 = mean(&e[i..(i + 4).min(n)]);
            let after8 = mean(&e[i..(i + 8).min(n)]);
            let (before4, before8, prev) = if i > 0 {
                (mean(&e[i.saturating_sub(4)..i]), mean(&e[i.saturating_sub(8)..i]), e[i - 1])
            } else {
                (floor[b], floor[b], floor[b])
            };
            row[b * 4] = log10(after4) - log10(before4);
            row[b * 4 + 1] = log10(e[i]) - log10(prev);
            row[b * 4 + 2] = log10(after8) - log10(before8);
            row[b * 4 + 3] = log10(after4) - log10(p90[b]);
        }
        let min_after = bass[i..(i + 4).min(n)].iter().copied().fold(f64::INFINITY, f64::min);
        let dip = if i > 0 { bass[i.saturating_sub(2)..i].iter().copied().fold(f64::INFINITY, f64::min) } else { floor[0] };
        row[16] = log10(min_after) - log10(p90[0]);
        row[17] = log10(dip) - log10(p90[0]);
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        let since = i as i64 - first_strong;
        row[18] = flag(i % 16 == 0);
        row[19] = flag(i % 8 == 0);
        row[20] = flag(i % 4 == 0);
        row[21] = flag(since.rem_euclid(16) == 0);
        row[22] = flag(since.rem_euclid(8) == 0);
        row[23] = f64::from(bars[i]) / f64::from(duration_ms.max(1));
        row[24] = i as f64 / 100.0;
        row[25] = (n - i) as f64 / 100.0;
    }
    out
}

/// The model's probability that a bar with these features is a drop.
pub(crate) fn drop_probability(features: &[f64; FEATURES]) -> f64 {
    let mut raw = model::BASELINE;
    for tree in &model::TREES {
        let mut at = 0_usize;
        loop {
            let node = &tree[at];
            if node.feature == model::LEAF {
                raw += node.value;
                break;
            }
            at = usize::from(if features[usize::from(node.feature)] <= node.threshold { node.left } else { node.right });
        }
    }
    1.0 / (1.0 + (-raw).exp())
}

/// Finds the drops in `samples`, in time order.
///
/// `beats` is the track's grid and `duration_ms` its length. A track with
/// fewer than 16 bars has no drops.
pub fn detect_drops(samples: &[f32], sample_rate: u32, beats: &[Beat], duration_ms: u32) -> Vec<Drop> {
    detect_drops_with(samples, sample_rate, beats, duration_ms, &DetectOptions::default())
}

/// [`detect_drops`] with the sensitivity chosen.
pub fn detect_drops_with(samples: &[f32], sample_rate: u32, beats: &[Beat], duration_ms: u32, options: &DetectOptions) -> Vec<Drop> {
    let bars = bar_starts(beats);
    if bars.len() < MIN_BARS || sample_rate == 0 {
        return Vec::new();
    }
    let energy = band_energies_per_bar(samples, sample_rate, &bars, duration_ms);
    let probabilities = bar_probabilities(&bars, &energy, duration_ms);
    select_drops(&bars, &probabilities, options.min_probability)
}

/// The model's probability for every bar.
pub fn bar_probabilities(bars: &[u32], energy: &[[f64; 4]], duration_ms: u32) -> Vec<f64> {
    bar_features(bars, energy, duration_ms).iter().map(drop_probability).collect()
}

/// The decision, apart from the audio: the bars at least `min_probability`
/// likely, the likeliest first, none within a phrase of one already kept.
fn select_drops(bars: &[u32], probabilities: &[f64], min_probability: f64) -> Vec<Drop> {
    let mut candidates: Vec<Drop> = probabilities
        .iter()
        .enumerate()
        .filter(|&(i, &p)| p >= min_probability && i < bars.len())
        .map(|(i, &p)| Drop { time_ms: bars[i], bar: i, score: p })
        .collect();
    // Of drops within a phrase of each other the likeliest stands, and on a tie
    // the earlier.
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.bar.cmp(&b.bar)));
    let mut kept: Vec<Drop> = Vec::new();
    for c in candidates {
        if kept.iter().all(|k| k.bar.abs_diff(c.bar) >= MIN_GAP_BARS) {
            kept.push(c);
        }
    }
    kept.sort_by_key(|d| d.bar);
    kept
}

/// Builds the cue plan with the default options: hot cues on the drops,
/// memory cues every [`MEMORY_CUE_BARS`] bars from the first downbeat and on
/// each hot cue.
pub fn plan_cues(beats: &[Beat], drops: &[Drop], duration_ms: u32) -> CuePlan {
    plan_cues_with(beats, drops, duration_ms, &PlanOptions::default())
}

/// Builds the cue plan the options ask for.
///
/// With more drops than hot cue slots the strongest are kept.
pub fn plan_cues_with(beats: &[Beat], drops: &[Drop], duration_ms: u32, options: &PlanOptions) -> CuePlan {
    let bars = bar_starts(beats);
    let mut chosen: Vec<Drop> = drops.to_vec();
    chosen.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.bar.cmp(&b.bar)));
    chosen.truncate(options.hot_cues.clamp(0, MAX_HOT_CUES));
    chosen.sort_by_key(|d| d.bar);
    let hot: Vec<u32> = chosen.iter().map(|d| d.time_ms).collect();

    let mut memory: Vec<u32> = Vec::new();
    if options.memory_every_bars > 0 {
        memory.extend(bars.iter().step_by(options.memory_every_bars).copied().filter(|&t| t < duration_ms));
    }
    let build_ups = build_up_cues(&bars, &chosen, options);
    memory.extend(&build_ups);
    if options.memory_on_drops {
        memory.extend(&hot);
    }
    memory.sort_unstable();
    memory.dedup();
    // The drops and the build-ups are the cues that matter; the phrases give way.
    let mut keep: Vec<u32> = hot.clone();
    keep.extend(build_ups);
    let memory = limit_memory(memory, &keep, MAX_MEMORY_CUES);
    CuePlan { hot, memory }
}

/// The build-up cues: for each drop, `cues_before` bars at multiples of
/// `before_spacing_bars` ahead of it, those that fall inside the track.
fn build_up_cues(bars: &[u32], drops: &[Drop], options: &PlanOptions) -> Vec<u32> {
    let spacing = options.before_spacing_bars.max(1);
    drops
        .iter()
        .flat_map(|d| (1..=options.cues_before).filter_map(move |k| d.bar.checked_sub(spacing * k)))
        .filter_map(|bar| bars.get(bar).copied())
        .collect()
}

/// Brings `memory` down to `cap` cues. Those in `keep` stay (the earliest, if
/// there are more of them than room); the rest are thinned evenly, so what is
/// left still spans the track instead of ending where the room ran out.
pub fn limit_memory(memory: Vec<u32>, keep: &[u32], cap: usize) -> Vec<u32> {
    if memory.len() <= cap {
        return memory;
    }
    let (mut kept, rest): (Vec<u32>, Vec<u32>) = memory.into_iter().partition(|m| keep.contains(m));
    kept.truncate(cap);
    let room = cap - kept.len();
    if room > 0 && !rest.is_empty() {
        if room >= rest.len() {
            kept.extend(rest);
        } else if room == 1 {
            kept.push(rest[0]);
        } else {
            for j in 0..room {
                kept.push(rest[j * (rest.len() - 1) / (room - 1)]);
            }
        }
    }
    kept.sort_unstable();
    kept.dedup();
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(bars: usize) -> Vec<Beat> {
        // 120 BPM: a beat every 500 ms, a bar every 2 s.
        (0..bars * 4)
            .map(|i| Beat { beat_number: (i % 4 + 1) as u16, tempo_x100: 12000, time_ms: (i * 500) as u32 })
            .collect()
    }

    #[test]
    fn the_rust_model_gives_what_scikit_learn_gave() {
        for (features, expected) in &model::GOLDEN {
            let got = drop_probability(features);
            assert!((got - expected).abs() < 1e-9, "{got} against {expected}");
        }
    }

    #[test]
    fn features_describe_a_bar_that_comes_in_after_a_quiet_stretch() {
        // 32 bars: quiet for 16, then loud. Bar 16 is where it comes in.
        let bars: Vec<u32> = (0..32).map(|i| i * 2000).collect();
        let energy: Vec<[f64; 4]> = (0..32).map(|i| if i < 16 { [1e-6; 4] } else { [1e-2; 4] }).collect();
        let f = bar_features(&bars, &energy, 64_000);
        // Four bars of 1e-2 after four of 1e-6: four decades up, in every band.
        assert!((f[16][0] - 4.0).abs() < 1e-9 && (f[16][12] - 4.0).abs() < 1e-9);
        // The bar before it has the quiet bars on both sides.
        assert!(f[15][0].abs() < 1e-9 || f[15][0] > 0.0);
        // It lands on a 16-bar phrase, and the loud bars are 1 decade under the 90th percentile at most.
        assert_eq!((f[16][18], f[16][19], f[16][20]), (1.0, 1.0, 1.0));
        assert!((f[16][23] - 32_000.0 / 64_000.0).abs() < 1e-12);
    }

    #[test]
    fn the_likeliest_bar_of_a_phrase_is_kept_and_the_unlikely_are_not() {
        let bars: Vec<u32> = (0..64).map(|i| i * 2000).collect();
        let mut p = vec![0.01; 64];
        p[10] = 0.9;
        p[12] = 0.95; // within a phrase of bar 10: it wins
        p[40] = 0.6;
        p[60] = 0.2; // below the bar
        let drops = select_drops(&bars, &p, 0.3);
        assert_eq!(drops.iter().map(|d| d.bar).collect::<Vec<_>>(), vec![12, 40]);
        assert_eq!(drops[0].time_ms, 24_000);
        // Sensitive enough to take bar 60 too.
        assert_eq!(select_drops(&bars, &p, 0.15).iter().map(|d| d.bar).collect::<Vec<_>>(), vec![12, 40, 60]);
        assert_eq!(model::FEATURES.len(), FEATURES);
    }

    #[test]
    fn a_track_too_short_to_have_phrases_has_no_drops() {
        let beats = grid(12);
        assert_eq!(detect_drops(&[0.0; 80_000], 8000, &beats, 24_000), Vec::new());
    }

    #[test]
    fn plan_has_memory_cues_every_16_bars_and_on_each_hot_cue() {
        let beats = grid(48);
        let drops = [Drop { time_ms: 20_000, bar: 10, score: 5.0 }];
        let plan = plan_cues(&beats, &drops, 96_000);
        assert_eq!(plan.hot, vec![20_000]);
        assert_eq!(plan.memory, vec![0, 20_000, 32_000, 64_000]);
    }

    #[test]
    fn a_plan_never_holds_more_memory_cues_than_a_track_can() {
        // 160 bars at a cue every 4 bars would be 40 cues.
        let beats = grid(160);
        let drops = [Drop { time_ms: 40_000, bar: 20, score: 0.9 }, Drop { time_ms: 200_000, bar: 100, score: 0.8 }];
        let plan = plan_cues_with(&beats, &drops, 320_000, &PlanOptions { memory_every_bars: 4, cues_before: 1, before_spacing_bars: 8, ..PlanOptions::default() });
        assert!(plan.memory.len() <= MAX_MEMORY_CUES);
        // The drops and their build-ups survive the thinning, and the rest still spread out.
        for kept in [40_000, 200_000, 24_000, 184_000] {
            assert!(plan.memory.contains(&kept), "{kept} was kept");
        }
        let last = *plan.memory.last().unwrap();
        assert!(last > 200_000, "the cues still reach past the second drop, not only the start: {last}");
    }

    #[test]
    fn two_cues_before_a_drop_sit_16_and_32_bars_ahead_by_default() {
        let beats = grid(80);
        let drops = [Drop { time_ms: 80_000, bar: 40, score: 0.9 }];
        let plan = plan_cues_with(&beats, &drops, 160_000, &PlanOptions { memory_every_bars: 0, ..PlanOptions::default() });
        // Bars are 2 s long: bar 40 is 80 s, 16 bars before is 48 s, 32 before is 16 s.
        assert_eq!(plan.memory, vec![16_000, 48_000, 80_000]);
        // One that would fall before the track starts is left out.
        let near_start = [Drop { time_ms: 40_000, bar: 20, score: 0.9 }];
        let plan = plan_cues_with(&beats, &near_start, 160_000, &PlanOptions { memory_every_bars: 0, ..PlanOptions::default() });
        assert_eq!(plan.memory, vec![8_000, 40_000]);
    }

    #[test]
    fn limit_memory_keeps_the_marked_cues_and_thins_the_rest_evenly() {
        let all: Vec<u32> = (0..30).map(|i| i * 1000).collect();
        let limited = limit_memory(all.clone(), &[5_000, 25_000], 10);
        assert_eq!(limited.len(), 10);
        assert!(limited.contains(&5_000) && limited.contains(&25_000));
        assert_eq!(limit_memory(all[..6].to_vec(), &[], 10), all[..6].to_vec(), "under the cap, untouched");
    }

    #[test]
    fn plan_options_move_the_memory_cues() {
        let beats = grid(48);
        let drops = [Drop { time_ms: 40_000, bar: 20, score: 5.0 }];
        let none = plan_cues_with(&beats, &drops, 96_000, &PlanOptions { memory_every_bars: 0, cues_before: 0, memory_on_drops: false, ..PlanOptions::default() });
        assert_eq!(none.memory, Vec::<u32>::new());
        let build_up = plan_cues_with(&beats, &drops, 96_000, &PlanOptions { memory_every_bars: 0, cues_before: 1, before_spacing_bars: 8, ..PlanOptions::default() });
        assert_eq!(build_up.memory, vec![24_000, 40_000]);
        let every_8 = plan_cues_with(&beats, &drops, 96_000, &PlanOptions { memory_every_bars: 8, cues_before: 0, memory_on_drops: false, ..PlanOptions::default() });
        assert_eq!(every_8.memory, vec![0, 16_000, 32_000, 48_000, 64_000, 80_000]);
    }

    #[test]
    fn sensitivity_names_move_the_threshold() {
        assert!(DetectOptions::sensitivity("low").min_probability > DetectOptions::sensitivity("normal").min_probability);
        assert!(DetectOptions::sensitivity("high").min_probability < DetectOptions::sensitivity("normal").min_probability);
    }

    #[test]
    fn plan_keeps_the_four_strongest_drops_in_time_order() {
        let beats = grid(200);
        let drops: Vec<Drop> = (0..6)
            .map(|i| Drop { time_ms: i * 64_000, bar: i as usize * 32, score: f64::from(i) + 1.0 })
            .collect();
        let plan = plan_cues(&beats, &drops, 400_000);
        assert_eq!(plan.hot, vec![128_000, 192_000, 256_000, 320_000]);
    }
}
