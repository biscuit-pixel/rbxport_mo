//! Prints the drops and cue plan found in audio files.
//!
//! `cargo run --release -p rbl-analysis --example drops -- <file>...`
//! Read-only: it decodes each file and writes nothing.

#![allow(
    clippy::expect_used,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::print_stdout,
    reason = "a developer tool run by hand, not part of the app"
)]

fn main() {
    for path in std::env::args().skip(1) {
        let audio = match rbl_audio::decode_mono(std::path::Path::new(&path), Some(1800.0)) {
            Ok(audio) => audio,
            Err(e) => {
                println!("{path}\terror\t{e}");
                continue;
            }
        };
        let mut options = rbl_analysis::AnalysisPreset::Rbxport.options();
        options.drops = Some(rbl_analysis::drops::DetectOptions::default());
        let analysis = rbl_analysis::analyse_with(&audio.samples, audio.sample_rate, options);
        let duration_ms = (audio.duration_secs() * 1000.0) as u32;
        let plan = rbl_analysis::drops::plan_cues(&analysis.tempo.beats, &analysis.drops, duration_ms);
        if std::env::var_os("DUMP").is_some() {
            let bars = rbl_analysis::drops::bar_starts(&analysis.tempo.beats);
            let e = rbl_analysis::drops::bass_per_bar(&audio.samples, audio.sample_rate, &bars, duration_ms);
            let top = e.iter().copied().fold(0.0, f64::max);
            let line: Vec<String> = bars.iter().zip(&e).map(|(t, v)| format!("{}:{:.0}", t / 1000, v / top * 99.0)).collect();
            println!("{}", line.join(" "));
        }
        if std::env::var_os("SCORES").is_some() {
            let all: Vec<(u32, String)> = analysis.drops.iter().map(|d| (d.time_ms, format!("{:.1}", d.score))).collect();
            println!("SCORES\t{path}\t{all:?}");
        }
        println!("{path}\tbpm={:.2}\thot={:?}\tmemory={:?}", analysis.tempo.bpm, plan.hot, plan.memory);
    }
}
