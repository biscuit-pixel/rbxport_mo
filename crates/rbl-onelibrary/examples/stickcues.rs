//! Read-only: shows how cues and their colours are stored in a COPY of
//! `exportLibrary.db`, and counts them by colour.
//!
//! `cargo run --release -p rbl-onelibrary --example stickcues -- <exportLibrary.db copy>`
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
    let mut q = conn.prepare("SELECT sql FROM sqlite_master WHERE name IN ('cue','content')").unwrap();
    for sql in q.query_map([], |r| r.get::<_, String>(0)).unwrap().flatten() {
        println!("{sql}\n");
    }
    let mut q = conn
        .prepare("SELECT kind, colorTableIndex, COUNT(*) FROM cue GROUP BY kind, colorTableIndex ORDER BY COUNT(*) DESC")
        .unwrap();
    println!("-- kind, colorTableIndex, count");
    for r in q.query_map([], |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, i64>(2)?))).unwrap().flatten() {
        println!("{r:?}");
    }
}
