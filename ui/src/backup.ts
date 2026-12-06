/**
 * Settings › Backup's pieces in the shell: the system's save dialog for where
 * a backup goes, its file picker for one to restore, and the restore itself,
 * which the shell finishes by restarting Hotline
 * (crates/hotline-app/src/backup.rs). Making and reading a backup is the
 * desk's, over its own wire (`backup.create`, `backup.inspect`).
 */

import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

/** Where to save a backup, or null when the dialog was dismissed. */
export async function chooseBackupDestination(): Promise<string | null> {
	return await invoke<string | null>("backup_save_dialog");
}

/** A backup file to restore, or null when the picker was dismissed. */
export async function pickBackupFile(): Promise<string | null> {
	try {
		const picked = await open({ multiple: false, directory: false, filters: [{ name: "Hotline backup", extensions: ["hotlinebackup"] }] });
		return typeof picked === "string" ? picked : null;
	} catch {
		return null;
	}
}

/** Restores the backup the person was shown as `digest`; Hotline restarts once it is staged. */
export async function restoreBackup(path: string, digest: string): Promise<void> {
	await invoke("restore_backup", { path, digest });
}
