//! Read-only: summarises the hot cues of the tracks in one playlist folder of a
//! COPY of `exportLibrary.db`, by colour.
//!
//! `cargo run --release -p rbl-onelibrary --example stickdataset -- <db copy> <folder id> [cyan index]`
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::print_stdout,
    clippy::pedantic,
    reason = "a developer tool run by hand, not part of the app"
)]

use std::collections::BTreeMap;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("a copy of exportLibrary.db");
    let folder: i64 = args.next().expect("a folder id").parse().unwrap();
    let cyan: i64 = args.next().map_or(8, |v| v.parse().unwrap());
    let db = rbl_onelibrary::ExportLibrary::open_read_only(std::path::Path::new(&path)).expect("open the copy");
    let conn = db.connection();
    let mut q = conn
        .prepare(
            "SELECT DISTINCT pc.content_id FROM playlist_content pc JOIN playlist p ON p.playlist_id = pc.playlist_id WHERE p.playlist_id_parent = ?1",
        )
        .unwrap();
    let tracks: Vec<i64> = q.query_map([folder], |r| r.get(0)).unwrap().flatten().collect();
    println!("tracks in the folder: {}", tracks.len());
    let (mut with_hot, mut with_cyan, mut cyan_total, mut other_total) = (0, 0, 0, 0);
    let mut by_colour: BTreeMap<(i64, i64), i64> = BTreeMap::new();
    let mut cyan_per_track: BTreeMap<i64, i64> = BTreeMap::new();
    let mut hot_per_track: BTreeMap<i64, i64> = BTreeMap::new();
    for id in &tracks {
        let mut c = conn
            .prepare("SELECT kind, COALESCE(colorTableIndex, 0) FROM cue WHERE content_id = ?1 AND kind <> 0")
            .unwrap();
        let cues: Vec<(i64, i64)> = c.query_map([id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect();
        if !cues.is_empty() {
            with_hot += 1;
        }
        *hot_per_track.entry(cues.len() as i64).or_default() += 1;
        let n_cyan = cues.iter().filter(|(_, col)| *col == cyan).count() as i64;
        if n_cyan > 0 {
            with_cyan += 1;
        }
        *cyan_per_track.entry(n_cyan).or_default() += 1;
        for (k, col) in cues {
            *by_colour.entry((k, col)).or_default() += 1;
            if col == cyan {
                cyan_total += 1;
            } else {
                other_total += 1;
            }
        }
    }
    println!("tracks with any hot cue: {with_hot}; with a cyan one: {with_cyan}");
    println!("hot cues: {cyan_total} cyan, {other_total} other");
    println!("tracks by number of hot cues: {hot_per_track:?}");
    println!("tracks by number of cyan cues: {cyan_per_track:?}");
    println!("(kind, colourIndex) -> count: {by_colour:?}");
}
