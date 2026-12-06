//! Builds a throwaway rekordbox library for trying the app on.
//!
//! `cargo run --release -p rbl-analysis --example testlib -- <dir> <audio file>...`
//!
//! It makes a fixture library under `<dir>` whose first tracks are the given
//! audio files, and writes `<dir>/options.json`. Start the app with
//! `RBXPORT_OPTIONS=<dir>/options.json` and it opens this library and
//! nothing else. The audio files are only read.

#![allow(
    clippy::expect_used,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::print_stdout,
    reason = "a developer tool run by hand, not part of the app"
)]

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = std::path::PathBuf::from(args.next().expect("a directory"));
    let files: Vec<String> = args.collect();
    std::fs::create_dir_all(&dir).expect("create dir");
    let shape = rbl_db::fixture::Shape { tracks: files.len().max(1), playlists: 1, tracks_per_playlist: files.len().max(1), history_sessions: 0, ..Default::default() };
    let location = rbl_db::fixture::build(&dir, shape).expect("build fixture");
    for (i, file) in files.iter().enumerate() {
        let audio = rbl_audio::decode_mono(std::path::Path::new(file), None).expect("decode");
        let seconds = audio.duration_secs() as u32;
        rbl_db::fixture::point_at_audio(&location, i, file, seconds).expect("point at audio");
    }
    let master = dir.join("master.db");
    rbl_db::fixture::write_options_json(&dir.join("options.json"), &master.to_string_lossy(), &location.passphrase).expect("options");
    println!("library: {}\noptions: {}", master.display(), dir.join("options.json").display());
}
