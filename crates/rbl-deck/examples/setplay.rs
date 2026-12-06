//! SET PLANNER's live playback on the real device, quietly, with its
//! dropouts counted: `cargo run -p rbl-deck --example setplay -- a.mp3 b.mp3`.
#![allow(clippy::pedantic, clippy::expect_used, clippy::print_stdout)]
use std::path::PathBuf;
use std::time::Duration;

use rbl_deck::render::{Envelope, RenderClip, RenderSettings};
use rbl_deck::set_player::SetPlayer;

fn main() {
    let files: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let seconds: f64 = std::env::var("SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(10.0);
    let shapes = [(1.03, 0.0_f32), (0.97, 0.0), (1.0, 0.0), (1.05, 0.0)];
    let clips: Vec<RenderClip> = files
        .iter()
        .enumerate()
        .map(|(i, f)| RenderClip {
            path: f.clone(),
            start_sec: 0.0,
            from_sec: 30.0,
            to_sec: 30.0 + seconds + 5.0,
            ratio: shapes[i % 4].0,
            semitones: shapes[i % 4].1,
            fade_in_sec: 0.0,
            fade_out_sec: 0.0,
            fade_in_curve: 0.0,
            fade_out_curve: 0.0,
            gain_db: 0.0,
            volume: Envelope::default(),
            low: Envelope::default(),
            mid: Envelope::default(),
            high: Envelope::default(),
        })
        .collect();
    let settings = RenderSettings { master_gain_db: -24.0, ..RenderSettings::default() };
    let player = SetPlayer::start(clips, &settings, 0.0, None).expect("start");
    println!("device rate {}", player.rate());
    for _ in 0..(seconds as usize) {
        std::thread::sleep(Duration::from_secs(1));
        println!(
            "at {:5.2} s  dropout {:5.2} s  slowest block {:6.1} ms",
            player.position_sec(),
            player.starved_sec(),
            player.slowest_block_ms()
        );
    }
}
