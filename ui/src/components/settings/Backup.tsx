import { useEffect, useState } from "react";
import { chooseBackupDestination, pickBackupFile, restoreBackup } from "../../backup";
import type { BackupMade, BackupStatus, BackupSummary } from "../../generated/contract";
import { isDesktop, openLink, revealPath } from "../../native";
import { Refusal } from "../../ui/Refusal";
import { wire } from "../../wire";
import { FlatGroup, type Scope } from "./Group";
import { Confirm, ListRow, RowKey } from "./Rows";

/** What the page needs from the shell, handed in so a test can stand in for it. */
export type BackupShell = {
	chooseDestination(): Promise<string | null>;
	pickFile(): Promise<string | null>;
	restore(path: string, digest: string): Promise<void>;
	reveal(path: string): Promise<void>;
};

const SHELL: BackupShell = {
	chooseDestination: chooseBackupDestination,
	pickFile: pickBackupFile,
	restore: restoreBackup,
	reveal: revealPath,
};

/** The page says a few words; what a backup holds and how a restore behaves is in the docs. */
const DOCS = "https://hotline.dev/docs/reference/backup/";

type Restoring =
	| { step: "reading"; path: string }
	| { step: "confirm"; path: string; summary: BackupSummary }
	| { step: "restoring"; path: string; summary: BackupSummary };

/**
 * Settings › Backup: one file of this desk's teammates, conversations,
 * settings and files, and a restore from one. On a desk on another
 * computer the file would be that computer's, so the page says how it is
 * done there instead of offering buttons that cannot work here.
 */
export function BackupSection({
	remote,
	deskName,
	scope,
	shell = SHELL,
}: {
	/** The open desk runs on another computer, or this window is a browser. */
	remote: boolean;
	/** What the rail calls the open desk. */
	deskName: string;
	scope?: Scope;
	shell?: BackupShell;
}) {
	if (remote) return <ElsewhereNote deskName={deskName} scope={scope} />;
	return <HereSection scope={scope} shell={shell} />;
}

function HereSection({ scope, shell }: { scope?: Scope; shell: BackupShell }) {
	const [status, setStatus] = useState<BackupStatus>({});
	const [busy, setBusy] = useState(false);
	const [made, setMade] = useState<BackupMade | null>(null);
	const [restoring, setRestoring] = useState<Restoring | null>(null);
	const [problem, setProblem] = useState<string | null>(null);

	useEffect(() => {
		let current = true;
		void wire
			.command("backup.status", {})
			.then((next) => current && setStatus(next))
			.catch(() => {});
		return () => {
			current = false;
		};
	}, []);

	const backUp = async () => {
		setProblem(null);
		const path = await shell.chooseDestination().catch((error: unknown) => {
			setProblem(message(error));
			return null;
		});
		if (path === null) return;
		setBusy(true);
		try {
			const next = await wire.command("backup.create", { path });
			setMade(next);
			setStatus((was) => ({ ...was, lastBackup: next }));
		} catch (error) {
			setProblem(message(error));
		} finally {
			setBusy(false);
		}
	};

	const choose = async () => {
		setProblem(null);
		const path = await shell.pickFile();
		if (path === null) return;
		setRestoring({ step: "reading", path });
		try {
			const summary = await wire.command("backup.inspect", { path });
			setRestoring({ step: "confirm", path, summary });
		} catch (error) {
			setRestoring(null);
			setProblem(message(error));
		}
	};

	const release = async () => {
		setProblem(null);
		setBusy(true);
		try {
			setStatus(await wire.command("backup.release", {}));
		} catch (error) {
			setProblem(message(error));
		} finally {
			setBusy(false);
		}
	};

	const restore = async () => {
		if (restoring?.step !== "confirm") return;
		const { path, summary } = restoring;
		setProblem(null);
		setRestoring({ step: "restoring", path, summary });
		try {
			// Hotline restarts once the restore is staged, and this window with it.
			await shell.restore(path, summary.digest);
		} catch (error) {
			setRestoring({ step: "confirm", path, summary });
			setProblem(message(error));
		}
	};

	const last = made ?? status.lastBackup ?? null;
	const lastRestore = status.lastRestore ?? null;
	return (
		<>
			<FlatGroup title="Back up" where={scope?.desk}>
				<ListRow title="Back up this desk" detail="Not encrypted · no saved keys">
					<RowKey disabled={busy || restoring !== null} tip="Choose a file" onClick={() => void backUp()}>
						{busy ? "Backing up…" : "Back up…"}
					</RowKey>
				</ListRow>
				{last !== null && (
					<section data-testid="last-backup" className="flex flex-col">
						<ListRow
							title={made !== null ? "Saved" : "Last backup"}
							detail={`${when(last.summary.createdAt)} · ${size(last.size)} · ${fileName(last.path)}`}
						>
							<RowKey tip="Show the file" onClick={() => void shell.reveal(last.path)}>
								Show
							</RowKey>
						</ListRow>
					</section>
				)}
				{made !== null && made.leftOut.length > 0 && <ListRow title="Left out" detail={made.leftOut.join(", ")} />}
				<ListRow title="About backups">
					<RowKey tip="Open the docs" onClick={() => void openLink(DOCS)}>
						Docs
					</RowKey>
				</ListRow>
			</FlatGroup>
			<FlatGroup title="Restore" where={scope?.desk}>
				{status.heldSince !== undefined && (
					<section data-testid="held" className="flex flex-col">
						<ListRow title="Restored teammates held">
							<RowKey disabled={busy} tip="Release the hold" onClick={() => void release()}>
								Release
							</RowKey>
						</ListRow>
					</section>
				)}
				{restoring === null && (
					<ListRow title="Restore from a backup">
						<RowKey disabled={busy} tip="Choose a backup" onClick={() => void choose()}>
							Choose…
						</RowKey>
					</ListRow>
				)}
				{restoring?.step === "reading" && <ListRow title="Reading the backup…" detail={fileName(restoring.path)} />}
				{restoring !== null && restoring.step !== "reading" && (
					<RestoreConfirm
						path={restoring.path}
						summary={restoring.summary}
						working={restoring.step === "restoring"}
						onRestore={() => void restore()}
						onCancel={() => {
							setRestoring(null);
							setProblem(null);
						}}
					/>
				)}
				{lastRestore !== null && restoring === null && (
					<section data-testid="last-restore" className="flex flex-col">
						<ListRow
							title={`Restored ${lastRestore.file}`}
							detail={`${when(lastRestore.at)}${lastRestore.madeHere ? "" : " · as data only"}`}
						>
							<RowKey tip="Desk before restore" onClick={() => void shell.reveal(lastRestore.safetyBackup)}>
								Show
							</RowKey>
						</ListRow>
					</section>
				)}
				{status.restoreProblem !== undefined && restoring === null && (
					<section data-testid="restore-problem" className="flex flex-col">
						<ListRow
							danger
							title="Restore not made"
							detail={`${when(status.restoreProblem.at)}. ${status.restoreProblem.message}`}
						/>
					</section>
				)}
			</FlatGroup>
			{problem !== null && <Refusal message={problem} />}
		</>
	);
}

/** What the chosen backup holds, and what restoring it replaces, before the person says yes. */
function RestoreConfirm({
	path,
	summary,
	working,
	onRestore,
	onCancel,
}: {
	path: string;
	summary: BackupSummary;
	working: boolean;
	onRestore(): void;
	onCancel(): void;
}) {
	return (
		<section data-testid="restore-confirm" className="flex flex-col">
			<ListRow mono title={fileName(path)} detail={`From ${summary.deskName}, ${when(summary.createdAt)}, Hotline ${summary.appVersion}`} />
			<ListRow title="Holds" detail={counts(summary)} />
			{!summary.madeHere && (
				<section data-testid="not-made-here" className="flex flex-col">
					<ListRow title="Not made on this desk" detail="Restores as data only" />
				</section>
			)}
			{summary.madeHere && summary.programs.length > 0 && <ListRow title="Programs it starts" detail={summary.programs.join(", ")} />}
			{summary.lostHere.length > 0 && (
				<section data-testid="lost-here" className="flex flex-col">
					<ListRow title="Lost by restoring" detail={summary.lostHere.join(", ")} />
				</section>
			)}
			<ListRow title={working ? "Restoring…" : "Replace this desk's data?"}>
				<Confirm keep="Cancel" act="Restore and restart" busy={working} holdKeep onKeep={onCancel} onAct={onRestore} />
			</ListRow>
		</section>
	);
}

/** A desk on another computer: its backups are made there, with the two commands. */
function ElsewhereNote({ deskName, scope }: { deskName: string; scope?: Scope }) {
	const where = deskName === "" ? "another computer" : deskName;
	return (
		<FlatGroup title="Back up" where={scope?.desk}>
			<p className="group-hint" data-testid="backup-elsewhere">
				On {where}: <code>hotline backup</code>, <code>hotline restore &lt;file&gt;</code>
			</p>
			<ListRow title="About backups">
				<RowKey tip="Open the docs" onClick={() => void openLink(DOCS)}>
					Docs
				</RowKey>
			</ListRow>
		</FlatGroup>
	);
}

function counts(summary: BackupSummary): string {
	const parts: [number, string][] = [
		[summary.teammates, "teammate"],
		[summary.conversations, "conversation"],
		[summary.threads, "thread"],
		[summary.schedules, "schedule"],
		[summary.skills, "skill"],
		[summary.toolSources, "tool source"],
		[summary.inboundSources, "inbound source"],
		[summary.files, "file"],
	];
	return `${parts.map(([n, noun]) => `${n} ${noun}${n === 1 ? "" : "s"}`).join(" · ")} · ${size(summary.bytes)}`;
}

function size(bytes: number): string {
	if (bytes < 1024 * 1024) return `${Math.max(1, Math.ceil(bytes / 1024))} KB`;
	if (bytes < 1024 ** 3) return `${(bytes / 1024 ** 2).toFixed(1)} MB`;
	return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
}

function when(ms: number): string {
	return new Date(ms).toLocaleString(undefined, { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit" });
}

function fileName(path: string): string {
	return path.split(/[\\/]/).pop() ?? path;
}

function message(error: unknown): string {
	return error instanceof Error ? error.message : String(error);
}

/** Whether the open desk's backups are made through this window: a desktop window on this computer's own desk. */
export function backsUpHere(kind: "local" | "remote" | undefined): boolean {
	return isDesktop() && kind !== "remote";
}
