//! Session backup made before the first permanent action.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

static SESSION_BACKUP: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn backup_saves() -> Result<PathBuf, String> {
    let mut session = SESSION_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(path) = session.as_ref() {
        return Ok(path.clone());
    }
    let local = std::env::var_os("LOCALAPPDATA").filter(|path| !path.is_empty()).ok_or("LOCALAPPDATA is missing")?;
    let saved = PathBuf::from(local).join("RSDragonwilds").join("Saved");
    let mut time = SYSTEMTIME::default();
    // SAFETY: time is a valid writable SYSTEMTIME for the duration of the call.
    unsafe { GetLocalTime(&mut time) };
    let backup = crate::data_dir().join("backups").join(folder_name(&time));
    copy_saves(&saved, &backup)?;
    crate::log::line(&format!("save backup: {}", backup.display()));
    *session = Some(backup.clone());
    Ok(backup)
}

fn folder_name(time: &SYSTEMTIME) -> String {
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond
    )
}

fn copy_saves(saved: &Path, backup: &Path) -> Result<(), String> {
    let mut sources = Vec::new();
    for name in ["SaveGames", "SaveCharacters"] {
        let source = saved.join(name);
        match fs::symlink_metadata(&source) {
            Ok(meta) if meta.is_dir() => sources.push((name, source)),
            Ok(_) => return Err(format!("{} is not a directory", source.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", source.display())),
        }
    }
    if sources.is_empty() {
        return Err(format!("No SaveGames or SaveCharacters in {}", saved.display()));
    }
    let parent = backup.parent().ok_or("Backup path has no parent")?;
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    fs::create_dir(backup).map_err(|e| format!("{}: {e}", backup.display()))?;
    for (name, source) in sources {
        if let Err(error) = copy_dir(&source, &backup.join(name)) {
            return match fs::remove_dir_all(backup) {
                Ok(()) => Err(error),
                Err(e) => Err(format!("{error}; could not remove incomplete backup {}: {e}", backup.display())),
            };
        }
    }
    Ok(())
}

fn copy_dir(source: &Path, dest: &Path) -> Result<(), String> {
    fs::create_dir(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    for entry in fs::read_dir(source).map_err(|e| format!("{}: {e}", source.display()))? {
        let entry = entry.map_err(|e| format!("{}: {e}", source.display()))?;
        let from = entry.path();
        let to = dest.join(entry.file_name());
        let ty = entry.file_type().map_err(|e| format!("{}: {e}", from.display()))?;
        if ty.is_dir() {
            copy_dir(&from, &to)?;
        } else if ty.is_file() {
            fs::copy(&from, &to).map_err(|e| format!("{} -> {}: {e}", from.display(), to.display()))?;
        } else {
            return Err(format!("Unsupported save entry: {}", from.display()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn formats_the_backup_folder_name() {
        let time = SYSTEMTIME { wYear: 2026, wMonth: 2, wDay: 3, wHour: 4, wMinute: 5, wSecond: 6, ..Default::default() };
        assert_eq!(folder_name(&time), "20260203-040506");
    }

    #[test]
    fn copies_save_folders_recursively_and_skips_a_missing_one() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("dw-backup-test-{}-{nanos}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let saved = root.join("Saved");
        let first = root.join("backups").join("20260203-040506");
        assert!(copy_saves(&saved, &first).is_err());
        assert!(!first.exists());

        let nested = saved.join("SaveGames").join("profile");
        fs::create_dir_all(nested.join("empty")).unwrap();
        fs::write(nested.join("world.sav"), [0, 42, 255]).unwrap();
        copy_saves(&saved, &first).unwrap();
        let copied = first.join("SaveGames").join("profile");
        assert_eq!(fs::read(copied.join("world.sav")).unwrap(), [0, 42, 255]);
        assert!(copied.join("empty").is_dir());
        assert!(!first.join("SaveCharacters").exists());

        fs::create_dir(saved.join("SaveCharacters")).unwrap();
        fs::write(saved.join("SaveCharacters").join("player.sav"), [7, 8, 9]).unwrap();
        fs::write(nested.join("world.sav"), [1]).unwrap();
        assert!(copy_saves(&saved, &first).is_err());
        assert_eq!(fs::read(copied.join("world.sav")).unwrap(), [0, 42, 255]);
        let second = first.with_file_name("20260203-040507");
        copy_saves(&saved, &second).unwrap();
        assert_eq!(fs::read(second.join("SaveCharacters").join("player.sav")).unwrap(), [7, 8, 9]);
        fs::remove_dir_all(root).unwrap();
    }
}
