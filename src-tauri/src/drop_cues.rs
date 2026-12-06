//! Drop cues after the fact: re-detecting a track's drops, and resetting the
//! cues and analysis the detector (or anyone) made.
//!
//! The first pass runs inside the analysis (`analysis.rs`). These are the
//! repair tools for when it got a track wrong: throw away the track's hot and
//! memory cues and detect again with other settings, or just clear them.
//!
//! Every command is one library edit like the cue commands': refused while
//! rekordbox holds the library, one track's cues re-read afterwards, and
//! `cues:changed` naming the track so a deck showing it refetches.

use std::sync::Arc;

use serde::Deserialize;
use tauri::State;

use crate::analysis::{self, DropOptions};
use crate::commands::{blocking, write_error};
use crate::error::{AppError, AppResult, ErrorKind};
use crate::state::AppState;

/// Which of a track's cues a reset removes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CueScope {
    Hot,
    Memory,
    All,
}

impl CueScope {
    /// Whether a cue of this `kind` is in the scope. Kind 0 is a memory cue,
    /// 4 the active memory loop, everything else a hot cue.
    fn covers(self, kind: u8) -> bool {
        let memory = kind == rbl_index::Cue::MEMORY || kind == rbl_index::Cue::ACTIVE_LOOP;
        match self {
            Self::Hot => !memory,
            Self::Memory => memory,
            Self::All => true,
        }
    }
}

fn not_in_library() -> AppError {
    AppError::new(ErrorKind::NotFound, "That track is not in the library.")
}

/// Deletes the cues of `scope` from each track, in one writer. Resolves to how
/// many cues went.
pub(crate) fn delete_cues(state: &AppState, library: &rbl_index::Library, tracks: &[String], scope: CueScope) -> AppResult<u32> {
    let mut doomed: Vec<String> = Vec::new();
    for track in tracks {
        let Some(row) = library.row_of(track) else { return Err(not_in_library()) };
        doomed.extend(library.cues_of(row).iter().filter(|cue| scope.covers(cue.kind)).map(|cue| cue.id.to_string()));
    }
    if doomed.is_empty() {
        return Ok(0);
    }
    let count = u32::try_from(doomed.len()).unwrap_or(u32::MAX);
    state
        .write(|writer| {
            for cue in &doomed {
                writer.delete_cue(cue)?;
            }
            Ok(())
        })
        .map_err(write_error)?;
    let db = state.open_read_only().map_err(write_error)?;
    for track in tracks {
        rbl_index::reload_cues_of(&db, library, track).map_err(|e| AppError::new(ErrorKind::Internal, e.to_string()))?;
    }
    Ok(count)
}

fn announce_cues<R: tauri::Runtime>(app: &tauri::AppHandle<R>, tracks: &[String]) {
    for track in tracks {
        let _ = tauri::Emitter::emit(app, "cues:changed", track);
    }
}

/// Removes the hot cues, the memory cues, or both from each track. Resolves to
/// how many cues were removed.
#[tauri::command]
pub async fn reset_track_cues<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, Arc<AppState>>,
    tracks: Vec<String>,
    scope: CueScope,
) -> AppResult<u32> {
    let library = state.library()?;
    let state = Arc::clone(&state);
    let ids = tracks.clone();
    let removed = blocking("reset_track_cues", move || {
        if analysis::library_locked(&state) {
            return Err(AppError::new(ErrorKind::ReadOnly, "rekordbox is running. Quit it before editing cues."));
        }
        let _edit = state.edit_gate.lock();
        delete_cues(&state, &library, &ids, scope)
    })
    .await?;
    announce_cues(&app, &tracks);
    Ok(removed)
}

/// Clears each track's analysis: the BPM, key and grid on the row, and the
/// analysis files themselves. The tracks read as not analysed afterwards and
/// can be analysed again. Cues are kept. Resolves to how many tracks were
/// cleared; a track whose analysis is locked is refused.
#[tauri::command]
pub async fn reset_track_analysis<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, Arc<AppState>>,
    editor: State<'_, Arc<crate::grid::GridEditor>>,
    tracks: Vec<String>,
) -> AppResult<u32> {
    let library = state.library()?;
    let share = state.share_root();
    let state = Arc::clone(&state);
    let editor = Arc::clone(&editor);
    let ids = tracks.clone();
    let cleared = blocking("reset_track_analysis", move || {
        if analysis::library_locked(&state) {
            return Err(AppError::new(ErrorKind::ReadOnly, "rekordbox is running. Quit it before resetting analysis."));
        }
        clear_analyses(&state, &library, &share, &editor, &ids)
    })
    .await?;
    for track in &tracks {
        let _ = tauri::Emitter::emit(&app, "analysis:changed", track);
    }
    Ok(cleared)
}

/// The clearing itself, apart from the command: for each track the row first,
/// then its files. Takes the edit and file guards itself.
pub(crate) fn clear_analyses(
    state: &AppState,
    library: &rbl_index::Library,
    share: &std::path::Path,
    editor: &crate::grid::GridEditor,
    tracks: &[String],
) -> AppResult<u32> {
    let _edit = state.edit_gate.lock();
    let _files = state.analysis_write.lock();
    let mut cleared = 0;
    for track in tracks {
        let Some(row) = library.row_of(track) else { return Err(not_in_library()) };
        analysis::ensure_analysis_unlocked(state, editor, track)?;
        let relative = state.analysis_path_of(library, row as usize, track);
        // The row first, then the files: a row naming files that are gone
        // is worse than files nothing names.
        state.write(|writer| writer.clear_analysis(track)).map_err(write_error)?;
        if !relative.is_empty() {
            let dat = rbl_anlz::resolve(share, &relative);
            for file in [dat.clone(), rbl_anlz::sibling(&dat, "EXT"), rbl_anlz::sibling(&dat, "2EX")] {
                match std::fs::remove_file(&file) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => tracing::warn!(file = %file.display(), error = %e, "could not remove an analysis file"),
                }
            }
        }
        editor.forget_history(track);
        cleared += 1;
    }
    Ok(cleared)
}

/// What a re-detection set.
#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedetectResult {
    pub hot: u32,
    pub memory: u32,
}

/// Finds the track's drops again, on its existing beat grid, and sets the cues
/// the options ask for. With `replace` the track's hot and memory cues are
/// removed first, so a wrong detection can be swept away and redone with
/// another sensitivity; without it the new cues go into free slots and places
/// only.
#[tauri::command]
pub async fn redetect_drop_cues<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, Arc<AppState>>,
    editor: State<'_, Arc<crate::grid::GridEditor>>,
    track: String,
    options: Option<DropOptions>,
    replace: bool,
) -> AppResult<RedetectResult> {
    let library = state.library()?;
    let share = state.share_root();
    let state = Arc::clone(&state);
    let editor = Arc::clone(&editor);
    let options = options.unwrap_or_default();
    let id = track.clone();
    let result = blocking("redetect_drop_cues", move || {
        if analysis::library_locked(&state) {
            return Err(AppError::new(ErrorKind::ReadOnly, "rekordbox is running. Quit it before setting cues."));
        }
        let Some(row) = library.row_of(&id) else { return Err(not_in_library()) };
        let path = library.folder_path.get(row as usize);
        if path.is_empty() {
            return Err(AppError::new(ErrorKind::NotFound, "That track has no file path."));
        }
        let relative = state.analysis_path_of(&library, row as usize, &id);
        let grid = (!relative.is_empty())
            .then(|| rbl_anlz::Anlz::read(&rbl_anlz::resolve(&share, &relative)).ok().and_then(|file| file.beat_grid()))
            .flatten()
            .filter(|beats| !beats.is_empty())
            .ok_or_else(|| AppError::new(ErrorKind::NotFound, "Analyse the track first: it has no beat grid to find drops on."))?;
        let audio = rbl_audio::decode_mono(std::path::Path::new(path), Some(analysis::DECODE_CAP_SECS))
            .map_err(|e| analysis::decode_error(&e))?;
        let beats: Vec<rbl_analysis::Beat> = grid
            .iter()
            .map(|b| rbl_analysis::Beat { beat_number: b.beat_number, tempo_x100: b.tempo_x100, time_ms: b.time_ms })
            .collect();
        let drops = rbl_analysis::drops::detect_drops_with(
            &audio.samples, audio.sample_rate, &beats, duration_ms(audio.duration_secs()), &options.detect(),
        );

        let _edit = state.edit_gate.lock();
        analysis::ensure_analysis_unlocked(&state, &editor, &id)?;
        if replace {
            delete_cues(&state, &library, std::slice::from_ref(&id), CueScope::All)?;
        }
        let (hot, memory) = analysis::add_drop_cues_counted(&state, &library, &id, &grid, &drops, audio.duration_secs(), &options)?;
        Ok(RedetectResult { hot, memory })
    })
    .await?;
    announce_cues(&app, std::slice::from_ref(&track));
    Ok(result)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a track length in milliseconds, far inside u32")]
fn duration_ms(secs: f64) -> u32 {
    (secs * 1000.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tests::unanalysed_click_track;

    fn cues_now(state: &AppState, library: &rbl_index::Library, track: &str) -> Vec<rbl_index::Cue> {
        let db = state.open_read_only().unwrap();
        rbl_index::reload_cues_of(&db, library, track).unwrap();
        library.cues_of(library.row_of(track).unwrap())
    }

    #[test]
    fn resetting_cues_removes_only_the_scope_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let (state, _location) = unanalysed_click_track(dir.path());
        let library = state.library().unwrap();
        let track = rbl_db::fixture::track_id(0);
        state
            .write(|writer| {
                writer.add_cue(&track, 1, 10_000)?; // hot A
                writer.add_cue(&track, 2, 20_000)?; // hot B
                writer.add_cue(&track, 0, 10_000)?; // memory
                writer.add_cue(&track, 0, 30_000)?; // memory
                Ok(())
            })
            .unwrap();
        assert_eq!(cues_now(&state, &library, &track).len(), 4);

        assert_eq!(delete_cues(&state, &library, std::slice::from_ref(&track), CueScope::Hot).unwrap(), 2);
        let left = cues_now(&state, &library, &track);
        assert!(left.iter().all(rbl_index::Cue::is_memory) && left.len() == 2, "only the memory cues are left");

        assert_eq!(delete_cues(&state, &library, std::slice::from_ref(&track), CueScope::Hot).unwrap(), 0, "nothing to do the second time");
        assert_eq!(delete_cues(&state, &library, std::slice::from_ref(&track), CueScope::All).unwrap(), 2);
        assert!(cues_now(&state, &library, &track).is_empty());
    }

    #[test]
    fn resetting_analysis_clears_the_row_and_removes_the_files() {
        let dir = tempfile::tempdir().unwrap();
        let (state, location) = unanalysed_click_track(dir.path());
        let share = location.share_root.clone();
        let library = state.library().unwrap();
        let editor = crate::grid::GridEditor::at(&dir.path().join("editor"));
        let track = rbl_db::fixture::track_id(0);

        let result = analysis::analyse_and_save(&state, &library, &share, &track, rbl_analysis::AnalysisPreset::Rbxport,
            &analysis::AnalysisSettings::default(), &editor, None).expect("analysed");
        let dat = rbl_anlz::resolve(&share, &result.analysis_path);
        let files = [dat.clone(), rbl_anlz::sibling(&dat, "EXT"), rbl_anlz::sibling(&dat, "2EX")];
        assert!(files.iter().all(|f| f.exists()), "the analysis wrote its three files");

        assert_eq!(clear_analyses(&state, &library, &share, &editor, std::slice::from_ref(&track)).unwrap(), 1);
        assert!(files.iter().all(|f| !f.exists()), "the files are gone");
        let db = rbl_db::Library::open(location, rbl_db::OpenMode::ReadOnly).unwrap();
        let analysed: i64 = db.connection()
            .query_row("SELECT Analysed FROM djmdContent WHERE ID = ?1", [&track], |r| r.get(0)).unwrap();
        let path: String = db.connection()
            .query_row("SELECT AnalysisDataPath FROM djmdContent WHERE ID = ?1", [&track], |r| r.get(0)).unwrap();
        assert_eq!((analysed, path.as_str()), (0, ""), "and the row reads as not analysed");
    }

    #[test]
    fn a_track_with_no_drops_gets_memory_cues_and_keeps_its_hot_cue() {
        let dir = tempfile::tempdir().unwrap();
        let (state, location) = unanalysed_click_track(dir.path());
        let share = location.share_root.clone();
        let library = state.library().unwrap();
        let editor = crate::grid::GridEditor::at(&dir.path().join("editor"));
        let track = rbl_db::fixture::track_id(0);
        analysis::analyse_and_save(&state, &library, &share, &track, rbl_analysis::AnalysisPreset::Rbxport,
            &analysis::AnalysisSettings::default(), &editor, None).expect("analysed");
        state.write(|writer| writer.add_cue(&track, 1, 5_000).map(|_| ())).unwrap();
        // Re-read, as every cue edit does, so the index knows the hot cue.
        assert_eq!(cues_now(&state, &library, &track).len(), 1);

        let relative = state.analysis_path_of(&library, 0, &track);
        let grid = rbl_anlz::Anlz::read(&rbl_anlz::resolve(&share, &relative)).ok().and_then(|f| f.beat_grid()).expect("a grid");
        let (hot, memory) = analysis::add_drop_cues_counted(&state, &library, &track, &grid, &[], 20.0, &DropOptions::default()).unwrap();
        assert_eq!(hot, 0, "no drops, no new hot cue");
        assert!(memory >= 1, "the first downbeat gets its memory cue");
        let now = cues_now(&state, &library, &track);
        assert_eq!(now.iter().filter(|c| !c.is_memory()).count(), 1, "the hand-set hot cue is untouched");
    }

    #[test]
    fn the_memory_cue_on_a_drop_is_aqua_and_the_others_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let (state, location) = unanalysed_click_track(dir.path());
        let share = location.share_root.clone();
        let library = state.library().unwrap();
        let editor = crate::grid::GridEditor::at(&dir.path().join("editor"));
        let track = rbl_db::fixture::track_id(0);
        analysis::analyse_and_save(&state, &library, &share, &track, rbl_analysis::AnalysisPreset::Rbxport,
            &analysis::AnalysisSettings::default(), &editor, None).expect("analysed");
        let relative = state.analysis_path_of(&library, 0, &track);
        let grid = rbl_anlz::Anlz::read(&rbl_anlz::resolve(&share, &relative)).ok().and_then(|f| f.beat_grid()).expect("a grid");
        let drop_at = grid.iter().filter(|b| b.beat_number == 1).nth(4).expect("a fifth bar").time_ms;
        let drops = [rbl_analysis::drops::Drop { time_ms: drop_at, bar: 4, score: 0.9 }];
        analysis::add_drop_cues_counted(&state, &library, &track, &grid, &drops, 20.0, &DropOptions::default()).unwrap();

        let db = rbl_db::Library::open(location, rbl_db::OpenMode::ReadOnly).unwrap();
        let mut q = db.connection()
            .prepare("SELECT InMsec, Color FROM djmdCue WHERE ContentID = ?1 AND Kind = 0 AND rb_local_deleted = 0 ORDER BY InMsec").unwrap();
        let memory: Vec<(i64, i64)> = q.query_map([&track], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect();
        let on_drop = memory.iter().find(|(ms, _)| *ms == i64::from(drop_at)).expect("a memory cue on the drop");
        assert_eq!(on_drop.1, 5, "aqua, the sixth of the library's eight memory colours");
        assert!(memory.iter().filter(|(ms, _)| *ms != i64::from(drop_at)).all(|(_, colour)| *colour == 255), "the phrase cues stay uncoloured");
    }
}
