//! Read-only: lists the playlists (and folders) in a copy of `exportLibrary.db`.
//!
//! `cargo run --release -p rbl-onelibrary --example stickplaylists -- <exportLibrary.db>`
//! Point it at a COPY of the stick's file, never the stick's own.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::print_stdout,
    clippy::pedantic,
    reason = "a developer tool run by hand, not part of the app"
)]

fn main() {
    let path = std::env::args().nth(1).expect("path to a copy of exportLibrary.db");
    let db = rbl_onelibrary::ExportLibrary::open_read_only(std::path::Path::new(&path)).expect("open the copy");
    let conn = db.connection();
    let mut q = conn
        .prepare("SELECT playlist_id, COALESCE(playlist_id_parent, 0), name, attribute FROM playlist ORDER BY sequenceNo")
        .unwrap();
    let rows: Vec<(i64, i64, String, i64)> = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .flatten()
        .collect();
    for (id, parent, name, attribute) in &rows {
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM playlist_content WHERE playlist_id = ?1", [id], |r| r.get(0))
            .unwrap_or(-1);
        println!("{id}\tparent={parent}\t{}\t{name}\t({n} tracks)", if *attribute != 0 { "FOLDER" } else { "list  " });
    }
    let tracks: i64 = conn.query_row("SELECT COUNT(*) FROM content", [], |r| r.get(0)).unwrap_or(-1);
    println!("-- {} playlists/folders, {tracks} tracks in all", rows.len());
}
