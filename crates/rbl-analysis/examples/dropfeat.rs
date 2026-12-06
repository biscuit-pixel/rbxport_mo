//! Dumps per-bar band energies for training a drop model.
//!
//! `cargo run --release -p rbl-analysis --example dropfeat -- <file>...`
//! One JSON line per file: its path, duration and, for each bar, the start
//! (ms) and four band energies. Read-only.
#![allow(
    clippy::expect_used,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::print_stdout,
    reason = "a developer tool run by hand, not part of the app"
)]

fn main() {
    for path in std::env::args().skip(1) {
        let Ok(audio) = rbl_audio::decode_mono(std::path::Path::new(&path), Some(1800.0)) else {
            println!("{{\"path\":{path:?},\"error\":true}}");
            continue;
        };
        let options = rbl_analysis::AnalysisPreset::Rbxport.options();
        let analysis = rbl_analysis::analyse_with(&audio.samples, audio.sample_rate, options);
        let duration_ms = (audio.duration_secs() * 1000.0) as u32;
        let bars = rbl_analysis::drops::bar_starts(&analysis.tempo.beats);
        let e = rbl_analysis::drops::band_energies_per_bar(&audio.samples, audio.sample_rate, &bars, duration_ms);
        let times: Vec<String> = bars.iter().map(u32::to_string).collect();
        let energies: Vec<String> = e.iter().map(|b| format!("[{:.6e},{:.6e},{:.6e},{:.6e}]", b[0], b[1], b[2], b[3])).collect();
        println!(
            "{{\"path\":{path:?},\"bpm\":{:.2},\"duration_ms\":{duration_ms},\"bars\":[{}],\"energy\":[{}]}}",
            analysis.tempo.bpm,
            times.join(","),
            energies.join(",")
        );
    }
}
