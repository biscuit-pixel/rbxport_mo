//! SET PLANNER's "Render set…": the timeline mixed down to one WAV or MP3.
//!
//! The planner works out where each clip sits, how fast it plays and how it
//! fades; this resolves the tracks to files and hands the lot to
//! [`rbl_deck::render`]. The file is written beside the destination as
//! `.partial` and renamed into place only once it is complete, so a stopped
//! or failed render leaves nothing half-written where the user asked for it.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Runtime, State};

use crate::commands::blocking;
use crate::error::{AppError, AppResult, ErrorKind};
use crate::state::AppState;

pub const PROGRESS_EVENT: &str = "render:progress";

static RUNNING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderPointDto {
    pub sec: f64,
    pub value: f32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderClipDto {
    pub track: String,
    pub start_sec: f64,
    pub from_sec: f64,
    pub to_sec: f64,
    pub ratio: f64,
    #[serde(default)]
    pub semitones: f32,
    #[serde(default)]
    pub fade_in_sec: f64,
    #[serde(default)]
    pub fade_out_sec: f64,
    #[serde(default)]
    pub fade_in_curve: f32,
    #[serde(default)]
    pub fade_out_curve: f32,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub volume: Vec<RenderPointDto>,
    #[serde(default)]
    pub low: Vec<RenderPointDto>,
    #[serde(default)]
    pub mid: Vec<RenderPointDto>,
    #[serde(default)]
    pub high: Vec<RenderPointDto>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressorDto {
    pub enabled: bool,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
    pub knee_db: f32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderSettingsDto {
    /// "wav" or "mp3".
    pub format: String,
    pub master_gain_db: f32,
    pub compressor: CompressorDto,
    pub limiter: bool,
    pub ceiling_db: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderReportDto {
    pub seconds: f64,
    pub bytes: u64,
    pub peak_db: f32,
    pub compression_db: f32,
    /// Titles or ids of clips that could not be played.
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressDto {
    fraction: f64,
}

fn envelope(points: &[RenderPointDto]) -> rbl_deck::render::Envelope {
    let mut points: Vec<(f64, f32)> =
        points.iter().filter(|p| p.sec.is_finite() && p.value.is_finite()).map(|p| (p.sec, p.value)).collect();
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    rbl_deck::render::Envelope { points }
}

/// The planner's clips with their tracks' files, and each one's title.
fn resolve(
    library: &rbl_index::Library,
    state: &Arc<AppState>,
    clips: &[RenderClipDto],
) -> (Vec<rbl_deck::render::RenderClip>, Vec<String>) {
    let mut names = Vec::with_capacity(clips.len());
    let resolved = clips
        .iter()
        .map(|c| {
            let path = library
                .audio_path_of(&c.track)
                .map(PathBuf::from)
                .map(|p| crate::device_library::openable(state, &c.track, p))
                .unwrap_or_default();
            names.push(
                library
                    .row_of(&c.track)
                    .map(|row| library.title.get(row as usize).to_owned())
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| c.track.clone()),
            );
            rbl_deck::render::RenderClip {
                path,
                start_sec: c.start_sec,
                from_sec: c.from_sec,
                to_sec: c.to_sec,
                ratio: c.ratio,
                semitones: c.semitones,
                fade_in_sec: c.fade_in_sec,
                fade_out_sec: c.fade_out_sec,
                fade_in_curve: c.fade_in_curve,
                fade_out_curve: c.fade_out_curve,
                gain_db: c.gain_db,
                volume: envelope(&c.volume),
                low: envelope(&c.low),
                mid: envelope(&c.mid),
                high: envelope(&c.high),
            }
        })
        .collect();
    (resolved, names)
}

fn engine_settings(settings: &RenderSettingsDto) -> rbl_deck::render::RenderSettings {
    let c = &settings.compressor;
    rbl_deck::render::RenderSettings {
        rate: rbl_audio::compatibility::RATE,
        master_gain_db: settings.master_gain_db,
        compressor: rbl_deck::CompressorSettings {
            enabled: c.enabled,
            threshold_db: c.threshold_db,
            ratio: c.ratio,
            attack_ms: c.attack_ms,
            release_ms: c.release_ms,
            makeup_db: c.makeup_db,
            knee_db: c.knee_db,
        },
        limiter: settings.limiter,
        ceiling_db: settings.ceiling_db,
    }
}

// ---- playback ----

pub const POSITION_EVENT: &str = "planner:position";

/// The set playing, if one is; a new play replaces it.
static PLAYER: std::sync::Mutex<Option<rbl_deck::set_player::SetPlayer>> = std::sync::Mutex::new(None);
/// Bumped by every play and stop, so an old position reporter knows to quit.
static PLAY_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PositionDto {
    sec: f64,
    playing: bool,
}

/// Plays the set from `from_sec`, replacing whatever was playing. Its
/// position goes out as `planner:position` thirty times a second, and once
/// more with `playing: false` when it ends or is stopped.
#[tauri::command]
pub async fn planner_play<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, Arc<AppState>>,
    player: State<'_, Arc<crate::player::Player>>,
    clips: Vec<RenderClipDto>,
    settings: RenderSettingsDto,
    from_sec: f64,
) -> AppResult<()> {
    let library = state.library()?;
    let state = Arc::clone(&state);
    let device = player.device();
    blocking("planner_play", move || {
        let (resolved, _) = resolve(&library, &state, &clips);
        drop(library);
        let generation = PLAY_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        // The old one goes first: two streams on one device would both play.
        if let Ok(mut slot) = PLAYER.lock() {
            slot.take();
        }
        let started = rbl_deck::set_player::SetPlayer::start(resolved, &engine_settings(&settings), from_sec.max(0.0), device)
            .map_err(|e| AppError::new(ErrorKind::Internal, "The set could not be played.").with_detail(e.to_string()))?;
        PLAYER.lock().map_err(|e| AppError::internal(e.to_string()))?.replace(started);
        std::thread::Builder::new()
            .name("set-player-position".to_owned())
            .spawn(move || report_position(&app, generation))
            .map_err(|e| AppError::internal(e.to_string()))?;
        Ok(())
    })
    .await
}

fn report_position<R: Runtime>(app: &AppHandle<R>, generation: u64) {
    loop {
        std::thread::sleep(std::time::Duration::from_millis(33));
        if PLAY_GENERATION.load(Ordering::SeqCst) != generation {
            return;
        }
        let Ok(mut slot) = PLAYER.lock() else { return };
        let Some(player) = slot.as_ref() else { return };
        let sec = player.position_sec();
        if player.ended() {
            slot.take();
            drop(slot);
            let _ = app.emit(POSITION_EVENT, PositionDto { sec, playing: false });
            return;
        }
        drop(slot);
        let _ = app.emit(POSITION_EVENT, PositionDto { sec, playing: true });
    }
}

/// Stops the set; resolves to where it stopped, in seconds of the set.
#[tauri::command]
pub async fn planner_stop<R: Runtime>(app: AppHandle<R>) -> AppResult<Option<f64>> {
    blocking("planner_stop", move || {
        PLAY_GENERATION.fetch_add(1, Ordering::SeqCst);
        let stopped = PLAYER.lock().map_err(|e| AppError::internal(e.to_string()))?.take();
        let sec = stopped.as_ref().map(rbl_deck::set_player::SetPlayer::position_sec);
        drop(stopped);
        if let Some(sec) = sec {
            let _ = app.emit(POSITION_EVENT, PositionDto { sec, playing: false });
        }
        Ok(sec)
    })
    .await
}

/// Clears the running flag however the render ends.
struct Running;
impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

/// Writes rendered blocks to the encoder.
struct Writer(rbl_audio::compatibility::AudioWriter);
impl rbl_deck::render::RenderSink for Writer {
    fn write(&mut self, interleaved: &[f32]) -> std::io::Result<()> {
        self.0.write_interleaved(interleaved).map_err(|e| std::io::Error::other(e.to_string()))
    }
}

fn partial_of(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(std::ffi::OsStr::to_os_string).unwrap_or_default();
    name.push(".partial");
    path.with_file_name(name)
}

/// Renders the set to `path`. Progress goes out as `render:progress`; only
/// one render runs at a time, and `cancel_render` stops it.
#[tauri::command]
pub async fn render_set<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, Arc<AppState>>,
    clips: Vec<RenderClipDto>,
    settings: RenderSettingsDto,
    path: String,
) -> AppResult<RenderReportDto> {
    if clips.is_empty() {
        return Err(AppError::new(ErrorKind::NotFound, "There is nothing on the timeline to render."));
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err(AppError::new(ErrorKind::Internal, "A set is already being rendered. Wait for it, or stop it."));
    }
    let running = Running;
    STOP.store(false, Ordering::SeqCst);
    let library = state.library()?;
    let state = Arc::clone(&state);
    blocking("render_set", move || {
        let _running = running;
        let format = if settings.format.eq_ignore_ascii_case("mp3") {
            rbl_audio::compatibility::Format::Mp3
        } else {
            rbl_audio::compatibility::Format::Wav
        };
        let (render_clips, names) = resolve(&library, &state, &clips);
        drop(library);
        let render_settings = engine_settings(&settings);

        let destination = PathBuf::from(&path);
        let partial = partial_of(&destination);
        let _ = std::fs::remove_file(&partial);
        let writer = rbl_audio::compatibility::AudioWriter::create(&partial, format).map_err(|e| {
            AppError::new(ErrorKind::Internal, "The file could not be created.").with_detail(e.to_string())
        })?;
        let mut sink = Writer(writer);
        let mut last = -1.0_f64;
        let result = rbl_deck::render::render(&render_clips, &render_settings, &mut sink, &mut |fraction| {
            if fraction - last >= 0.005 || fraction >= 1.0 {
                last = fraction;
                let _ = app.emit(PROGRESS_EVENT, ProgressDto { fraction });
            }
            !STOP.load(Ordering::SeqCst)
        });
        let report = match result {
            Ok(report) => report,
            Err(e) => {
                drop(sink);
                let _ = std::fs::remove_file(&partial);
                return Err(match e {
                    rbl_deck::DeckError::Cancelled => AppError::new(ErrorKind::Cancelled, "Render stopped."),
                    other => AppError::new(ErrorKind::Internal, "The set could not be rendered.").with_detail(other.to_string()),
                });
            }
        };
        let bytes = sink.0.finish().map_err(|e| {
            let _ = std::fs::remove_file(&partial);
            AppError::new(ErrorKind::Internal, "The file could not be finished.").with_detail(e.to_string())
        })?;
        // The save dialog already asked about replacing it.
        let _ = std::fs::remove_file(&destination);
        std::fs::rename(&partial, &destination).map_err(|e| {
            AppError::new(ErrorKind::Internal, "The file could not be moved into place.").with_detail(e.to_string())
        })?;
        Ok(RenderReportDto {
            #[allow(clippy::cast_precision_loss, reason = "a set's length in frames is far below 2^52")]
            seconds: report.frames as f64 / f64::from(report.rate.max(1)),
            bytes,
            peak_db: if report.peak > 0.0 { 20.0 * report.peak.log10() } else { -120.0 },
            compression_db: report.compression_db,
            skipped: report.skipped.iter().map(|(i, _)| names.get(*i).cloned().unwrap_or_default()).collect(),
        })
    })
    .await
}

#[tauri::command]
pub fn cancel_render() {
    STOP.store(true, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_partial_file_sits_beside_the_destination() {
        assert_eq!(partial_of(Path::new("C:/sets/friday.mp3")), PathBuf::from("C:/sets/friday.mp3.partial"));
    }
}
