//! Settings › Backup's two pieces that need the shell: the system's save
//! dialog for where a backup goes, and the restore, which ends in a restart.
//! Making and reading a backup is the core's, over the desk's own wire
//! (`backup.create`, `backup.inspect`); a restore is not on the wire at all,
//! because it is finished by the next start of this process.

use hotline_core::desk::Desk;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_window_state::AppHandleExt;

fn main_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("Backups belong to the main window.".into())
    }
}

/// Where the person wants a backup saved, from the system's save dialog, or
/// nothing when it was dismissed. Nothing is written here.
#[tauri::command]
pub async fn backup_save_dialog(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<Option<String>, String> {
    main_window(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let Some(chosen) = app
            .dialog()
            .file()
            .set_file_name(hotline_core::backup::file_name())
            .add_filter("Hotline backup", &[hotline_core::backup::EXTENSION])
            .blocking_save_file()
        else {
            return Ok(None);
        };
        let path = chosen
            .into_path()
            .map_err(|error| format!("That place cannot be saved to: {error}"))?;
        Ok(Some(with_extension(path).display().to_string()))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// A name the person typed without the extension gets it, so the restore
/// picker finds the file again.
fn with_extension(path: PathBuf) -> PathBuf {
    if path.extension().and_then(|ext| ext.to_str()) == Some(hotline_core::backup::EXTENSION) {
        path
    } else {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(".");
        name.push(hotline_core::backup::EXTENSION);
        path.with_file_name(name)
    }
}

/// Restores the backup at `path`, which the person was shown as `digest`:
/// only while no teammate is working, holding new work off until the
/// restart. The backup is unpacked and checked, a backup of the desk as it
/// is now is written beside the room, and Hotline restarts to put the
/// restored room in place before it opens. Any failure before the restart
/// leaves the desk as it was.
#[tauri::command]
pub async fn restore_backup(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    path: String,
    digest: String,
) -> Result<(), String> {
    main_window(&window)?;
    let desk = app.state::<Arc<Desk>>().inner().clone();
    // Refused while a teammate works (`TEAMMATES_WORKING`), in its words.
    let held = desk.prepare_restart()?;
    let log = desk.log.clone();
    tauri::async_runtime::spawn_blocking(move || {
        hotline_core::backup::stage(&log, std::path::Path::new(&path), Some(&digest))
    })
    .await
    .map_err(|error| error.to_string())??;
    app.save_window_state(super::window_state_flags())
        .map_err(|error| error.to_string())?;
    // The lease is held through the restart: no turn starts in between.
    let _held = held;
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_typed_without_the_extension_gets_it() {
        assert_eq!(
            with_extension(PathBuf::from("/tmp/mine")),
            PathBuf::from("/tmp/mine.hotlinebackup")
        );
        assert_eq!(
            with_extension(PathBuf::from("/tmp/mine.hotlinebackup")),
            PathBuf::from("/tmp/mine.hotlinebackup")
        );
        assert_eq!(
            with_extension(PathBuf::from("/tmp/mine.zip")),
            PathBuf::from("/tmp/mine.zip.hotlinebackup")
        );
    }
}
