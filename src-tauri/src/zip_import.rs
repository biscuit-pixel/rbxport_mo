//! Zip files as playlists.
//!
//! A zip dropped on Playlists (or chosen with Import ZIP…) is unpacked to a
//! folder named after it, and that folder goes through the folder import: one
//! playlist named after the zip, holding the sound files in it. A zip dropped on
//! a playlist adds its sound files to that playlist.
//!
//! Only sound files are taken out (see [`rbl_db::import::AUDIO_EXTENSIONS`]);
//! covers, text files and everything else stay in the zip. The files go to a
//! folder of their own under Music, not into a temporary one: the library points
//! at them, so they have to stay.
//!
//! A zip is untrusted input, so it is read defensively: a name that climbs out
//! of the folder, a link, a macOS `._` resource fork, an encrypted entry and a
//! file that claims to be small and is not are all left out, and a zip that
//! asks for more than [`MAX_AUDIO_BYTES`] stops there.

use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

use zip::result::ZipError;
use zip::ZipArchive;

use crate::error::{AppError, AppResult, ErrorKind};

const GIB: u64 = 1 << 30;
/// Entries read from one zip, so a zip of millions of tiny files ends.
const MAX_ENTRIES: usize = 50_000;
/// One sound file out of a zip.
const MAX_FILE_BYTES: u64 = 4 * GIB;
/// All the sound taken from one zip.
const MAX_AUDIO_BYTES: u64 = 16 * GIB;
/// A file name, without the folder, that fits every file system.
const MAX_NAME_CHARS: usize = 120;

/// What came out of a zip.
#[derive(Debug, Clone)]
pub struct Extracted {
    /// The folder the sound files are in.
    pub dir: PathBuf,
    /// The zip's name without `.zip`: what the playlist is called.
    pub name: String,
    /// The sound files, as they are on disk now, in the zip's order.
    pub files: Vec<PathBuf>,
    /// Entries that were not sound, or not safe to take.
    pub ignored: u32,
    /// Sound files that could not be read, with why.
    pub unreadable: Vec<String>,
}

/// Whether `path` is a zip file by its name, and exists.
pub fn is_zip(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("zip")) && path.is_file()
}

/// Where unpacked zips go: `Music/rbexport_mø/ZIP imports`, or the folder beside
/// the user's home when the system names no Music folder.
pub fn extraction_root() -> PathBuf {
    dirs::audio_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join("Music")))
        .unwrap_or_else(std::env::temp_dir)
        .join("rbexport_mø")
        .join("ZIP imports")
}

/// A folder or file name every file system takes: no separators, colons, quotes
/// or control characters, no trailing dot or space, and not a name Windows
/// reserves.
fn safe_component(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c })
        .collect();
    let trimmed = replaced.trim_end_matches(['.', ' ']).trim_start();
    let mut out = if trimmed.is_empty() { "_".to_owned() } else { trimmed.to_owned() };
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        out.insert(0, '_');
    }
    if out.chars().count() > MAX_NAME_CHARS {
        // Keep the extension: a name cut through `.mp3` is not a sound file.
        let ext = Path::new(&out).extension().and_then(|e| e.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
        let keep = MAX_NAME_CHARS.saturating_sub(ext.chars().count());
        out = out.chars().take(keep).collect::<String>() + &ext;
    }
    out
}

/// `name` in `dir`, or `name (2)`, `name (3)`… when something else is there.
fn unique_in(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) => (stem.to_owned(), format!(".{ext}")),
        None => (name.to_owned(), String::new()),
    };
    (2_u32..100_000)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|path| !path.exists())
        // Past a hundred thousand twins, a name that cannot clash with a count.
        .unwrap_or_else(|| dir.join(format!("{stem} (many){ext}")))
}

/// Whether an entry is a link, which is never followed out of a zip.
fn is_link(mode: Option<u32>) -> bool {
    mode.is_some_and(|m| m & 0o170_000 == 0o120_000)
}

fn unreadable(zip: &Path) -> AppError {
    AppError::new(ErrorKind::Malformed, "That ZIP file could not be read. It may be damaged.")
        .with_detail(zip.display().to_string())
}

/// Takes the sound files out of `zip` into `root/<zip's name>`.
///
/// Flat: the zip's own folders are left behind, as the folder import does
/// (rekordbox flattens too), and two files of the same name come out as `name`
/// and `name (2)`. A file already there under the same name and size is the one
/// a first import left, so importing the same zip again reuses it instead of
/// writing a second copy.
pub fn extract_audio(zip: &Path, root: &Path) -> AppResult<Extracted> {
    let file = File::open(zip).map_err(|e| {
        AppError::new(ErrorKind::NotFound, "That ZIP file could not be opened.").with_detail(format!("{}: {e}", zip.display()))
    })?;
    let mut archive = ZipArchive::new(BufReader::new(file)).map_err(|_| unreadable(zip))?;
    let name = zip.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = root.join(safe_component(&name));
    let mut out = Extracted { dir: dir.clone(), name, files: Vec::new(), ignored: 0, unreadable: Vec::new() };
    let mut made_dir = false;
    let mut total = 0_u64;

    for index in 0..archive.len().min(MAX_ENTRIES) {
        let mut entry = match archive.by_index(index) {
            Ok(entry) => entry,
            // An encrypted entry, or one this reader does not know how to open.
            Err(ZipError::UnsupportedArchive(why)) => {
                out.unreadable.push(format!("entry {index}: {why}"));
                continue;
            }
            Err(e) => {
                out.unreadable.push(format!("entry {index}: {e}"));
                continue;
            }
        };
        if entry.is_dir() {
            continue;
        }
        // A name that is empty, absolute or climbs out is `None`.
        let Some(inner) = entry.enclosed_name() else {
            out.ignored += 1;
            continue;
        };
        let junk = inner.components().any(|c| c.as_os_str() == "__MACOSX");
        let Some(leaf) = inner.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            out.ignored += 1;
            continue;
        };
        // `._track.mp3` is a macOS resource fork that looks like a track.
        if junk || leaf.starts_with("._") || is_link(entry.unix_mode()) || !rbl_db::import::is_audio(Path::new(&leaf)) {
            out.ignored += 1;
            continue;
        }
        let size = entry.size();
        if size > MAX_FILE_BYTES {
            out.unreadable.push(format!("{leaf}: too large to unpack"));
            continue;
        }
        if total.saturating_add(size) > MAX_AUDIO_BYTES {
            out.unreadable.push(format!("{leaf}: the zip holds more sound than rbexport_mø will unpack at once"));
            break;
        }
        if !made_dir {
            fs::create_dir_all(&dir).map_err(|e| {
                AppError::new(ErrorKind::Internal, "The folder for the unpacked files could not be made.")
                    .with_detail(format!("{}: {e}", dir.display()))
            })?;
            made_dir = true;
        }
        let wanted = safe_component(&leaf);
        let target = dir.join(&wanted);
        // The file a first import of this zip left: use it as it is.
        if fs::metadata(&target).is_ok_and(|m| m.is_file() && m.len() == size) && !out.files.contains(&target) {
            total += size;
            out.files.push(target);
            continue;
        }
        let target = unique_in(&dir, &wanted);
        // `take` bounds what is written even if the entry lies about its size.
        let mut limited = (&mut entry).take(size.min(MAX_FILE_BYTES) + 1);
        let written = File::create(&target).and_then(|mut f| io::copy(&mut limited, &mut f));
        match written {
            Ok(n) if n == size => {
                total += n;
                out.files.push(target);
            }
            other => {
                let _ = fs::remove_file(&target);
                let why = match other {
                    Ok(_) => "its size is not what the zip says".to_owned(),
                    Err(e) => e.to_string(),
                };
                out.unreadable.push(format!("{leaf}: {why}"));
            }
        }
    }
    // A zip with no sound in it leaves no empty folder behind.
    if out.files.is_empty() && made_dir {
        let _ = fs::remove_dir(&dir);
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    /// A zip of `(name, bytes)` entries, in a temp folder.
    fn make_zip(dir: &Path, name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
        let path = dir.join(name);
        let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
        for (entry, bytes) in entries {
            writer.start_file(*entry, SimpleFileOptions::default()).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
        path
    }

    #[test]
    fn only_sound_files_come_out_and_the_folder_is_named_after_the_zip() {
        let dir = tempfile::tempdir().unwrap();
        let zip = make_zip(dir.path(), "Warm Up Pack.zip", &[
            ("Warm Up Pack/01 First.mp3", b"first"),
            ("Warm Up Pack/sub/02 Second.WAV", b"second!"),
            ("Warm Up Pack/cover.jpg", b"not sound"),
            ("Warm Up Pack/readme.txt", b"hello"),
        ]);
        let root = dir.path().join("out");
        let got = extract_audio(&zip, &root).unwrap();
        assert_eq!(got.name, "Warm Up Pack");
        assert_eq!(got.dir, root.join("Warm Up Pack"));
        let names: Vec<String> = got.files.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["01 First.mp3", "02 Second.WAV"], "flattened, in the zip's order");
        assert_eq!(fs::read(&got.files[1]).unwrap(), b"second!");
        assert_eq!(got.ignored, 2, "the cover and the text file stay in the zip");
        assert_eq!(got.unreadable, Vec::<String>::new());
    }

    #[test]
    fn unsafe_and_junk_entries_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let zip = make_zip(dir.path(), "Bad.zip", &[
            ("../escape.mp3", b"x"),
            ("/absolute.mp3", b"x"),
            ("__MACOSX/Pack/._real.mp3", b"fork"),
            ("Pack/._real.mp3", b"fork"),
            ("Pack/real.mp3", b"real"),
        ]);
        let root = dir.path().join("out");
        let got = extract_audio(&zip, &root).unwrap();
        assert_eq!(got.files.len(), 1);
        assert_eq!(got.files[0].file_name().unwrap(), "real.mp3");
        assert!(!dir.path().join("escape.mp3").exists() && !root.join("escape.mp3").exists(), "nothing climbed out");
        assert_eq!(got.ignored, 4);
    }

    #[test]
    fn two_files_of_the_same_name_both_survive() {
        let dir = tempfile::tempdir().unwrap();
        let zip = make_zip(dir.path(), "Twins.zip", &[("a/Track.mp3", b"one"), ("b/Track.mp3", b"second")]);
        let got = extract_audio(&zip, &dir.path().join("out")).unwrap();
        let names: Vec<String> = got.files.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["Track.mp3", "Track (2).mp3"]);
    }

    #[test]
    fn unpacking_the_same_zip_again_reuses_what_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let zip = make_zip(dir.path(), "Again.zip", &[("Track.mp3", b"same")]);
        let root = dir.path().join("out");
        let first = extract_audio(&zip, &root).unwrap();
        let second = extract_audio(&zip, &root).unwrap();
        assert_eq!(first.files, second.files, "the same file, not a `(2)` copy");
        assert_eq!(fs::read_dir(&second.dir).unwrap().count(), 1);
    }

    #[test]
    fn a_zip_without_sound_leaves_nothing_behind_and_a_damaged_one_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        let silent = make_zip(dir.path(), "Docs.zip", &[("readme.txt", b"hi")]);
        let got = extract_audio(&silent, &root).unwrap();
        assert!(got.files.is_empty() && !got.dir.exists());
        let broken = dir.path().join("Broken.zip");
        fs::write(&broken, b"this is not a zip file at all").unwrap();
        assert!(extract_audio(&broken, &root).is_err());
        assert!(!is_zip(&dir.path().join("missing.zip")), "a name alone is not a zip");
        assert!(is_zip(&silent));
    }

    #[test]
    fn names_are_made_safe_for_every_file_system() {
        assert_eq!(safe_component("a:b*c?.mp3"), "a_b_c_.mp3");
        assert_eq!(safe_component("CON.mp3"), "_CON.mp3");
        assert_eq!(safe_component("COM3"), "_COM3");
        assert_eq!(safe_component("trailing. "), "trailing");
        assert_eq!(safe_component("..."), "_");
        let long = format!("{}.mp3", "x".repeat(300));
        let cut = safe_component(&long);
        assert!(cut.chars().count() <= MAX_NAME_CHARS && Path::new(&cut).extension().is_some_and(|e| e == "mp3"));
    }

    /// A short silent mono WAV: valid enough for the importer to read.
    fn wav(seconds: u32) -> Vec<u8> {
        let rate = 8000_u32;
        let data_len = rate * seconds * 2;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16_u32.to_le_bytes());
        out.extend_from_slice(&1_u16.to_le_bytes());
        out.extend_from_slice(&1_u16.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&2_u16.to_le_bytes());
        out.extend_from_slice(&16_u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend(std::iter::repeat_n(0_u8, data_len as usize));
        out
    }

    /// The whole path a dropped zip takes: unpacked, imported, and a playlist
    /// made with the zip's name holding its sound files.
    #[test]
    fn a_zip_becomes_a_playlist_named_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let (state, _location) = crate::analysis::tests::unanalysed_click_track(dir.path());
        let zip = make_zip(dir.path(), "Friday Pack.zip", &[
            ("Friday Pack/one.wav", &wav(1)),
            ("Friday Pack/two.wav", &wav(2)),
            ("Friday Pack/cover.png", b"image"),
        ]);
        let unpacked = extract_audio(&zip, &dir.path().join("unpacked")).unwrap();
        assert_eq!(unpacked.files.len(), 2);

        let outcome = state
            .write(|writer| {
                writer.import_folder_as_playlist(&unpacked.name, "root", &unpacked.files, rbl_db::write::FolderClash::Ask, None)
            })
            .unwrap();
        let playlist = outcome.playlist.expect("a playlist was made");
        assert_eq!(outcome.imported.len(), 2, "both sound files were imported");
        assert!(outcome.conflict.is_none() && outcome.renamed.is_none());

        let db = state.open_read_only().unwrap();
        let name: String = db.connection().query_row("SELECT Name FROM djmdPlaylist WHERE ID = ?1", [&playlist], |r| r.get(0)).unwrap();
        let members: i64 = db.connection()
            .query_row("SELECT COUNT(*) FROM djmdSongPlaylist WHERE PlaylistID = ?1 AND rb_local_deleted = 0", [&playlist], |r| r.get(0)).unwrap();
        assert_eq!(name, "Friday Pack", "named after the zip, without .zip");
        assert_eq!(members, 2);

        // The same zip again meets the playlist it made: the app asks what to do.
        let again = state
            .write(|writer| {
                writer.import_folder_as_playlist(&unpacked.name, "root", &unpacked.files, rbl_db::write::FolderClash::Ask, None)
            })
            .unwrap();
        assert!(again.conflict.is_some() && again.playlist.is_none(), "a same-named list stops the import until the user says");
    }
}
