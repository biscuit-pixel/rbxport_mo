//! What SET PLANNER's live mix costs: how many times faster than real time it
//! mixes one, two and four overlapping stretched tracks.
//!
//! `cargo run -p rbl-deck --example setmixcost [file ...]` — with files, those
//! are mixed (MP3s included); without, a generated 44.1 kHz WAV is, at a
//! 48 kHz device rate so the decoder resamples as it would on most interfaces.
#![allow(clippy::pedantic, clippy::expect_used, clippy::print_stdout)]
use std::path::PathBuf;
use std::time::Instant;

use rbl_deck::render::{Envelope, RenderClip, RenderSettings, SetMix, SET_MIX_BLOCK};

fn wav(path: &std::path::Path, seconds: usize) {
    let frames = 44_100 * seconds;
    let mut data = Vec::with_capacity(frames * 4);
    let mut seed = 1_u32;
    for i in 0..frames {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = (seed >> 16) as f32 / 65_536.0 - 0.5;
        let t = i as f32 / 44_100.0;
        let v = ((t * 220.0 * std::f32::consts::TAU).sin() * 0.4 + noise * 0.2) * 20_000.0;
        let s = v as i16;
        data.extend_from_slice(&s.to_le_bytes());
        data.extend_from_slice(&s.to_le_bytes());
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&44_100u32.to_le_bytes());
    out.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    std::fs::write(path, out).expect("fixture");
}

fn clip(path: PathBuf, ratio: f64, semitones: f32, seconds: f64) -> RenderClip {
    RenderClip {
        path,
        start_sec: 0.0,
        from_sec: 10.0,
        to_sec: 10.0 + seconds,
        ratio,
        semitones,
        fade_in_sec: 4.0,
        fade_out_sec: 4.0,
        fade_in_curve: 0.0,
        fade_out_curve: 0.0,
        gain_db: 0.0,
        volume: Envelope::default(),
        low: Envelope::default(),
        mid: Envelope::default(),
        high: Envelope::default(),
    }
}

fn main() {
    let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let dir = std::env::temp_dir().join("setmixcost");
    let _ = std::fs::create_dir_all(&dir);
    let files = if args.is_empty() {
        let p = dir.join("tone.wav");
        wav(&p, 60);
        vec![p]
    } else {
        args
    };
    let seconds = 30.0;
    // SETMIX=plain: no stretching; SETMIX=bare: no compressor or limiter;
    // SETMIX=native: the file's own rate, no resampling.
    let mode = std::env::var("SETMIX").unwrap_or_default();
    let rate = if mode.contains("native") { 44_100 } else { 48_000 };
    let mut settings = RenderSettings { rate, ..RenderSettings::default() };
    if mode.contains("bare") {
        settings.compressor.enabled = false;
        settings.limiter = false;
    }
    let shapes = if mode.contains("plain") {
        [(1.0, 0.0); 4]
    } else {
        [(1.03, 0.0), (0.97, 2.0), (1.0, 0.0), (1.05, -1.0)]
    };
    for voices in [1_usize, 2, 4] {
        let clips: Vec<RenderClip> = (0..voices)
            .map(|i| {
                let (ratio, st) = shapes[i];
                clip(files[i % files.len()].clone(), ratio, st, seconds)
            })
            .collect();
        let mut mix = SetMix::new(clips, &settings, 0.0).expect("mix");
        let mut buf = vec![0.0_f32; SET_MIX_BLOCK * 2];
        let started = Instant::now();
        let mut frames = 0_u64;
        loop {
            let n = mix.next(&mut buf).expect("block");
            if n == 0 {
                break;
            }
            frames += n as u64;
        }
        let took = started.elapsed().as_secs_f64();
        let audio = frames as f64 / f64::from(rate);
        println!("{voices} voice(s): {audio:.1} s of audio in {took:.2} s — {:.1}x real time", audio / took);
    }
}
