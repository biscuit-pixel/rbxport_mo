//! Read-only: shows what changed most recently in the installed library.
//!
//! `cargo run --release -p rbl-analysis --example recent`
//! Opens `master.db` read-only and prints the tracks and cues touched last.
#![allow(
    clippy::expect_used,
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::pedantic,
    reason = "a developer tool run by hand, not part of the app"
)]

fn main() {
    let located = rbl_db::locate::locate().expect("locate the installed library");
    let location = located.into_location().expect("a library location");
    let lib = rbl_db::Library::open(location, rbl_db::OpenMode::ReadOnly).expect("open read-only");
    let conn = lib.connection();
    println!("-- the 12 tracks touched last: id, title, analysed, bpm, analysis path, updated");
    let mut s = conn
        .prepare("SELECT ID, Title, Analysed, BPM, AnalysisDataPath, updated_at FROM djmdContent WHERE rb_local_deleted = 0 ORDER BY updated_at DESC LIMIT 12")
        .unwrap();
    for r in s
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, Option<i64>>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, String>(5)?))
        })
        .unwrap()
        .flatten()
    {
        println!("{r:?}");
    }
    if let Ok(id) = std::env::var("TRACK") {
        let r: (String, String, i64, i64) = conn
            .query_row("SELECT Title, FolderPath, Length, BPM FROM djmdContent WHERE ID = ?1", [&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap();
        println!("-- track {id}: {r:?}");
        let mut s = conn.prepare("SELECT Kind, InMsec FROM djmdCue WHERE ContentID = ?1 AND rb_local_deleted = 0 ORDER BY InMsec").unwrap();
        let cues: Vec<(i64, i64)> = s.query_map([&id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect();
        println!("   cues (kind, ms): {cues:?}");
    }
    if let Ok(title) = std::env::var("TITLE") {
        let mut s = conn.prepare("SELECT ID, Title, FolderPath FROM djmdContent WHERE rb_local_deleted = 0 AND Title LIKE ?1").unwrap();
        let tracks: Vec<(String, String, String)> = s.query_map([format!("%{title}%")], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().flatten().collect();
        for (id, t, path) in tracks {
            println!("-- title match: {id} {t:?} {path}");
            let mut q = conn.prepare("SELECT p.Name FROM djmdSongPlaylist sp JOIN djmdPlaylist p ON p.ID = sp.PlaylistID WHERE sp.ContentID = ?1 AND sp.rb_local_deleted = 0 AND p.rb_local_deleted = 0").unwrap();
            let lists: Vec<String> = q.query_map([&id], |r| r.get(0)).unwrap().flatten().collect();
            println!("   in playlists: {lists:?}");
        }
    }
    if let Ok(frag) = std::env::var("PATHLIKE") {
        let mut s = conn.prepare("SELECT ID, Title, FolderPath, rb_local_deleted FROM djmdContent WHERE FolderPath LIKE ?1").unwrap();
        let rows: Vec<(String, String, String, i64)> = s.query_map([format!("%{frag}%")], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().flatten().collect();
        println!("-- path match {frag:?}: {} row(s)", rows.len());
        for r in rows { println!("   {r:?}"); }
    }
    if let Ok(folder) = std::env::var("FOLDER") {
        let id: String = conn.query_row("SELECT ID FROM djmdPlaylist WHERE Name LIKE ?1 AND rb_local_deleted = 0 LIMIT 1", [&folder], |r| r.get(0)).unwrap();
        let mut q = conn.prepare("SELECT ID, Name, Attribute FROM djmdPlaylist WHERE ParentID = ?1 AND rb_local_deleted = 0").unwrap();
        let lists: Vec<(String, String, i64)> = q.query_map([&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().flatten().collect();
        println!("-- folder {folder:?} ({id}): {} children", lists.len());
        let mut ids: std::collections::BTreeSet<String> = Default::default();
        for (pid, name, attr) in &lists {
            let mut t = conn.prepare("SELECT ContentID FROM djmdSongPlaylist WHERE PlaylistID = ?1 AND rb_local_deleted = 0").unwrap();
            let tr: Vec<String> = t.query_map([pid], |r| r.get(0)).unwrap().flatten().collect();
            println!("   {name:?} attr={attr} tracks={}", tr.len());
            ids.extend(tr);
        }
        println!("   unique tracks: {}", ids.len());
        let mut by: std::collections::BTreeMap<(i64, i64, i64), i64> = Default::default();
        let (mut with_hot, mut cyan_tracks) = (0, 0);
        for t in &ids {
            let mut c = conn.prepare("SELECT Kind, COALESCE(ColorTableIndex, -1), COALESCE(Color, -9) FROM djmdCue WHERE ContentID = ?1 AND rb_local_deleted = 0 AND Kind <> 0").unwrap();
            let cues: Vec<(i64, i64, i64)> = c.query_map([t], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().flatten().collect();
            if !cues.is_empty() { with_hot += 1; }
            if cues.iter().any(|c| c.1 == 8) { cyan_tracks += 1; }
            for c in cues { *by.entry(c).or_default() += 1; }
        }
        println!("   tracks with a hot cue: {with_hot}; with a cyan (index 8) one: {cyan_tracks}");
        println!("   (Kind, ColorTableIndex, Color) -> count: {by:?}");
    }
    if std::env::var_os("MEMCOLOURS").is_some() {
        let mut q = conn.prepare("SELECT Color, ColorTableIndex, COUNT(*) FROM djmdCue WHERE rb_local_deleted = 0 AND Kind = 0 GROUP BY Color, ColorTableIndex ORDER BY COUNT(*) DESC").unwrap();
        println!("-- memory cues in master.db by (Color, ColorTableIndex)");
        for r in q.query_map([], |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, i64>(2)?))).unwrap().flatten() {
            println!("   {r:?}");
        }
    }
    if std::env::var_os("AQUA").is_some() {
        let n: i64 = conn.query_row("SELECT COUNT(DISTINCT ContentID) FROM djmdCue WHERE Kind = 0 AND Color = 5 AND rb_local_deleted = 0", [], |r| r.get(0)).unwrap();
        println!("-- tracks with an aqua memory cue in master.db: {n}");
        let mut q = conn.prepare("SELECT p.Name, COUNT(DISTINCT sp.ContentID) FROM djmdSongPlaylist sp JOIN djmdPlaylist p ON p.ID = sp.PlaylistID WHERE sp.rb_local_deleted = 0 AND p.rb_local_deleted = 0 AND sp.ContentID IN (SELECT ContentID FROM djmdCue WHERE Kind = 0 AND Color = 5 AND rb_local_deleted = 0) GROUP BY p.Name ORDER BY 2 DESC").unwrap();
        for r in q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).unwrap().flatten() {
            println!("   {} aqua-cued tracks in {:?}", r.1, r.0);
        }
    }
    println!("-- counts");
    for (label, sql) in [
        ("tracks", "SELECT COUNT(*) FROM djmdContent WHERE rb_local_deleted = 0"),
        ("never analysed (Analysed = 0)", "SELECT COUNT(*) FROM djmdContent WHERE rb_local_deleted = 0 AND COALESCE(Analysed, 0) = 0"),
        ("cues", "SELECT COUNT(*) FROM djmdCue WHERE rb_local_deleted = 0"),
    ] {
        let n: i64 = conn.query_row(sql, [], |r| r.get(0)).unwrap();
        println!("{label}: {n}");
    }
    println!("-- the 12 cues touched last: id, track, kind, ms, deleted, updated");
    let mut s = conn
        .prepare("SELECT ID, ContentID, Kind, InMsec, rb_local_deleted, updated_at FROM djmdCue ORDER BY updated_at DESC LIMIT 12")
        .unwrap();
    for r in s
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?, r.get::<_, String>(5)?))
        })
        .unwrap()
        .flatten()
    {
        println!("{r:?}");
    }
}
