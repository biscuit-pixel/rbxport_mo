//! One-off repair: memory cues the drop feature coloured `6` (blue) get `5`
//! (aqua), through the library's own writer so the usual bookkeeping is kept.
//!
//! `BACKUP_DIR=<dir> cargo run --release -p rbl-analysis --example fixcolours`
//! Writes to the installed library: rekordbox must be closed, and take a copy of
//! `master.db` first. Before the drop feature no memory cue in the library had a
//! colour, so every cue found with `Color = 6` is one the feature wrote.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::print_stdout,
    clippy::pedantic,
    reason = "a developer tool run by hand, not part of the app"
)]

fn main() {
    let backup = std::env::var("BACKUP_DIR").expect("BACKUP_DIR: where the writer may keep its own backups");
    let location = rbl_db::locate::locate().expect("locate").into_location().expect("a library");
    let mut writer = rbl_db::write::Writer::open(location, backup).expect("open for writing (is rekordbox closed?)");
    let ids: Vec<String> = {
        let conn = writer.library().connection();
        let mut q = conn
            .prepare("SELECT ID FROM djmdCue WHERE Kind = 0 AND Color = 6 AND rb_local_deleted = 0")
            .unwrap();
        q.query_map([], |r| r.get::<_, String>(0)).unwrap().flatten().collect()
    };
    println!("memory cues coloured 6: {}", ids.len());
    for id in &ids {
        writer.set_cue_colour(id, Some(5)).expect("recolour");
    }
    println!("recoloured {} to aqua (5)", ids.len());
}
