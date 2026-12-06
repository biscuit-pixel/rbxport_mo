//! Read-only: lists the tracks of one playlist folder of a COPY of
//! `exportLibrary.db` with their audio and analysis file paths, as TSV.
//!
//! `cargo run --release -p rbl-onelibrary --example stickmap -- <db copy> <folder id>`
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::print_stdout,
    clippy::pedantic,
    reason = "a developer tool run by hand, not part of the app"
)]

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("a copy of exportLibrary.db");
    let folder: i64 = args.next().expect("a folder id").parse().unwrap();
    let db = rbl_onelibrary::ExportLibrary::open_read_only(std::path::Path::new(&path)).expect("open the copy");
    let conn = db.connection();
    let mut q = conn
        .prepare(
            "SELECT DISTINCT c.content_id, c.title, c.path, c.analysisDataFilePath, c.bpmx100, c.length
             FROM playlist_content pc
             JOIN playlist p ON p.playlist_id = pc.playlist_id
             JOIN content c ON c.content_id = pc.content_id
             WHERE p.playlist_id_parent = ?1 ORDER BY c.content_id",
        )
        .unwrap();
    for r in q
        .query_map([folder], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<i64>>(4)?, r.get::<_, Option<i64>>(5)?))
        })
        .unwrap()
        .flatten()
    {
        println!("{}\t{}\t{}\t{}\t{}\t{}", r.0, r.1.replace('\t', " "), r.2, r.3.unwrap_or_default(), r.4.unwrap_or(0), r.5.unwrap_or(0));
    }
}
