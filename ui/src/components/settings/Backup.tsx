import { type ReactNode, useEffect, useState } from "react";
import { chooseBackupDestination, pickBackupFile, restoreBackup } from "../../backup";
import type { BackupMade, BackupStatus, BackupSummary } from "../../generated/contract";
import { isDesktop, revealPath, writeClipboard } from "../../native";
import { Refusal } from "../../ui/Refusal";
import { wire } from "../../wire";
import { clockTime, shortDate, size } from "./format";
import { Group, type Scope } from "./Group";
import { SettingsPage } from "./Page";
import { DangerButton, Glyph, Row, RowText, TextKey, Value } from "./Rows";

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

/** Everything over a few words lives here: what a backup holds, how a restore behaves. */
const DOCS = "reference/backup/";

type Restoring =
	| { step: "reading"; path: string }
	| { step: "confirm"; path: string; summary: BackupSummary }
	| { step: "restoring"; path: string; summary: BackupSummary };

/** A refusal, and the group it answers. */
type Problem = { at: "backup" | "restore"; message: string };

/**
 * Settings › Backup (settings.css, the one system): one file of this desk's
 * teammates, conversations, settings and files, and a restore from one.
 * What needs the person stands first: restored teammates held, on the amber
 * glyph with Release; a restore not made, on the red cross. Restoring is
 * asked in place, in the one boxed surface. On a desk on another computer
 * the file would be that computer's, so the page gives the two commands to
 * run there instead of keys that cannot work here.
 */
export function BackupSection({
	remote,
	deskName,
	scope,
	onBack,
	shell = SHELL,
}: {
	/** The open desk runs on another computer, or this window is a browser. */
	remote: boolean;
	/** What the rail calls the open desk. */
	deskName: string;
	scope?: Scope;
	onBack?: (() => void) | undefined;
	shell?: BackupShell;
}) {
	if (remote) return <ElsewherePage deskName={deskName} scope={scope} onBack={onBack} />;
	return <HerePage scope={scope} onBack={onBack} shell={shell} />;
}

function HerePage({ scope, onBack, shell }: { scope?: Scope; onBack?: (() => void) | undefined; shell: BackupShell }) {
	const [status, setStatus] = useState<BackupStatus>({});
	const [backingUp, setBackingUp] = useState(false);
	const [releasing, setReleasing] = useState(false);
	const [why, setWhy] = useState(false);
	const [made, setMade] = useState<BackupMade | null>(null);
	const [restoring, setRestoring] = useState<Restoring | null>(null);
	const [problem, setProblem] = useState<Problem | null>(null);

	useEffect(() => {
		let current = true;
		void wire
			.command("backup.status", {})
			.then((next) => current && next !== null && typeof next === "object" && !Array.isArray(next) && setStatus(next))
			.catch(() => {});
		return () => {
			current = false;
		};
	}, []);

	const backUp = async () => {
		setProblem(null);
		const path = await shell.chooseDestination().catch((error: unknown) => {
			setProblem({ at: "backup", message: message(error) });
			return null;
		});
		if (path === null) return;
		setBackingUp(true);
		try {
			const next = await wire.command("backup.create", { path });
			setMade(next);
			setStatus((was) => ({ ...was, lastBackup: next }));
		} catch (error) {
			setProblem({ at: "backup", message: message(error) });
		} finally {
			setBackingUp(false);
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
			setProblem({ at: "restore", message: message(error) });
		}
	};

	const release = async () => {
		setProblem(null);
		setReleasing(true);
		try {
			setStatus(await wire.command("backup.release", {}));
		} catch (error) {
			setProblem({ at: "restore", message: message(error) });
		} finally {
			setReleasing(false);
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
			setProblem({ at: "restore", message: message(error) });
		}
	};

	const last = made ?? status.lastBackup ?? null;
	const lastRestore = status.lastRestore ?? null;
	const held = status.heldSince;
	const failed = restoring === null ? status.restoreProblem : undefined;
	const meta =
		held !== undefined ? (
			<span data-tone="warn">Teammates held</span>
		) : restoring?.step === "restoring" ? (
			"Restoring…"
		) : lastRestore !== null && (last === null || lastRestore.at > last.summary.createdAt) ? (
			`Restored ${shortDate(lastRestore.at)}`
		) : last !== null ? (
			`Last backup ${shortDate(last.summary.createdAt)}`
		) : (
			"No backup yet"
		);

	return (
		<SettingsPage title="Backup" meta={meta} scope={scope?.desk} docs={DOCS} onBack={onBack}>
			{(held !== undefined || failed !== undefined) && (
				<Group label="Needs you">
					{held !== undefined && (
						<Row glyph={<Glyph state="warn" label="Held" />} title="Restored teammates held" detail="Nothing starts by itself">
							<Value mono>{since(held)}</Value>
							<TextKey disabled={releasing} tip="Let them work" onClick={() => void release()}>
								Release
							</TextKey>
						</Row>
					)}
					{failed !== undefined && (
						<Row glyph={<Glyph state="broken" label="Failed" />} title="Restore not made" detail="Desk opened as it was">
							<Value mono>{when(failed.at)}</Value>
							<TextKey label="Why the restore was not made" expanded={why} onClick={() => setWhy(!why)}>
								Why
							</TextKey>
						</Row>
					)}
					{failed !== undefined && why && (
						<div className="set-block set-why">
							<pre className="refusal-detail selectable">{failed.message}</pre>
						</div>
					)}
				</Group>
			)}
			<Group title="Back up">
				<Row title="Back up this desk" detail="Not encrypted · no saved keys">
					<TextKey disabled={backingUp || restoring !== null} tip="Choose where" onClick={() => void backUp()}>
						{backingUp ? "Backing up…" : "Back up"}
					</TextKey>
				</Row>
				{last !== null && (
					<Row title={made !== null ? "Saved" : "Last backup"} detail={<span className="set-mono selectable">{middle(fileName(last.path))}</span>} tip={last.path}>
						<Value mono>{`${shortDate(last.summary.createdAt)} · ${size(last.size)}`}</Value>
						<TextKey tip="Show in Finder" onClick={() => void shell.reveal(last.path)}>
							Reveal
						</TextKey>
					</Row>
				)}
				{made !== null && made.leftOut.length > 0 && (
					<ListedRow title="Left out" items={made.leftOut} />
				)}
				{problem?.at === "backup" && <Refusal message={problem.message} />}
			</Group>
			<Group title="Restore">
				{restoring === null && (
					<Row title="Restore from a backup" detail="Replaces this desk's data">
						<TextKey disabled={backingUp} tip="Choose a backup" onClick={() => void choose()}>
							Choose
						</TextKey>
					</Row>
				)}
				{restoring?.step === "reading" && <Row title="Reading the backup…" detail={<span className="set-mono">{middle(fileName(restoring.path))}</span>} tip={restoring.path} />}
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
				{problem?.at === "restore" && <Refusal message={problem.message} />}
				{lastRestore !== null && restoring === null && (
					<Row title={`Restored from ${lastRestore.summary.deskName}`} detail={lastRestore.madeHere ? "With its grants" : "As data only"} tip={lastRestore.file}>
						<Value mono>{when(lastRestore.at)}</Value>
					</Row>
				)}
				{lastRestore !== null && restoring === null && (
					<Row title="Desk before restoring" detail={<span className="set-mono selectable">{middle(fileName(lastRestore.safetyBackup))}</span>} tip={lastRestore.safetyBackup}>
						<TextKey tip="Show in Finder" onClick={() => void shell.reveal(lastRestore.safetyBackup)}>
							Reveal
						</TextKey>
					</Row>
				)}
			</Group>
		</SettingsPage>
	);
}

/**
 * The yes, asked in place in the one boxed surface: whose backup and when,
 * what it holds, what it would start or could not keep, then the question.
 */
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
		<section data-testid="restore-confirm" className="set-callout set-restore" aria-label={`Backup from ${summary.deskName}`}>
			<Row title={`Backup from ${summary.deskName}`} detail={<span className="set-mono selectable">{middle(fileName(path))}</span>} tip={path}>
				<Value mono>{`${shortDate(summary.createdAt)} · ${size(summary.bytes)} · ${summary.appVersion}`}</Value>
			</Row>
			<dl className="set-counts" aria-label="What it holds">
				{counts(summary).map(([n, one, many]) => (
					<div key={one} className="set-count" data-none={n === 0 || undefined}>
						<dt>{n === 1 ? one : many}</dt>
						<dd>{n}</dd>
					</div>
				))}
			</dl>
			{summary.madeHere && summary.programs.length > 0 && (
				<ListedRow glyph={<Glyph state="warn" label="Starts programs" />} title="Programs it starts" items={summary.programs} />
			)}
			{!summary.madeHere && (
				<Row glyph={<Glyph state="warn" label="Not made here" />} title="Not made on this desk" detail="Restores as data only" />
			)}
			{summary.lostHere.length > 0 && (
				<ListedRow glyph={<Glyph state="warn" label="Lost" />} title="Lost by restoring" items={summary.lostHere} />
			)}
			<div className="set-row set-ask" data-confirm="">
				<RowText title={working ? "Restoring…" : "Replace this desk's data?"} detail={working ? "Hotline restarts to finish" : "Saved first, then restarts"} />
				<span className="set-end">
					<button type="button" className="set-key set-key-inline" disabled={working} onClick={onCancel}>
						Cancel
					</button>
					<DangerButton disabled={working} onClick={onRestore}>
						Restore and restart
					</DangerButton>
				</span>
			</div>
		</section>
	);
}

/**
 * A list a row names (what was left out, the programs a file starts): its
 * first in mono on the second line and how many at the right; Show opens
 * the rest under it.
 */
function ListedRow({ glyph, title, items }: { glyph?: ReactNode; title: string; items: string[] }) {
	const [open, setOpen] = useState(false);
	return (
		<>
			<Row glyph={glyph} title={title} detail={open ? undefined : <span className="set-mono">{items[0]}</span>} tip={items.join("\n")}>
				<Value mono>{items.length}</Value>
				{items.length > 1 && (
					<TextKey label={`${open ? "Hide" : "Show"} ${title.toLowerCase()}`} expanded={open} onClick={() => setOpen(!open)}>
						{open ? "Hide" : "Show"}
					</TextKey>
				)}
			</Row>
			{open && (
				<ul className="set-block set-list" aria-label={title}>
					{items.map((item) => (
						<li key={item} className="set-mono selectable">
							{item}
						</li>
					))}
				</ul>
			)}
		</>
	);
}

/** A desk on another computer: its backups are made there, by these two commands. */
function ElsewherePage({ deskName, scope, onBack }: { deskName: string; scope?: Scope; onBack?: (() => void) | undefined }) {
	// The head says which desk once (its scope); with one desk it names it here.
	const where = scope !== undefined || deskName === "" ? "that computer" : deskName;
	return (
		<SettingsPage title="Backup" meta={`Made on ${where}`} scope={scope?.desk} docs={DOCS} onBack={onBack}>
			<Group title="Run there">
				<CommandRow command="hotline backup <file>" what="Back up the desk" />
				<CommandRow command="hotline restore <file>" what="Restore a backup" />
			</Group>
		</SettingsPage>
	);
}

/** A command to run on the desk's computer, and Copy, which says Copied for a moment. */
function CommandRow({ command, what }: { command: string; what: string }) {
	const [copied, setCopied] = useState(false);
	useEffect(() => {
		if (!copied) return;
		const timer = window.setTimeout(() => setCopied(false), 1500);
		return () => window.clearTimeout(timer);
	}, [copied]);
	return (
		<Row title={<span className="selectable">{command}</span>} mono detail={what}>
			<TextKey label={`Copy ${command}`} onClick={() => void writeClipboard(command).then(() => setCopied(true), () => {})}>
				{copied ? "Copied" : "Copy"}
			</TextKey>
		</Row>
	);
}

/** What a backup holds, as the confirmation's grid counts it. */
export function counts(summary: BackupSummary): [number, string, string][] {
	return [
		[summary.teammates, "teammate", "teammates"],
		[summary.conversations, "conversation", "conversations"],
		[summary.threads, "thread", "threads"],
		[summary.schedules, "schedule", "schedules"],
		[summary.skills, "skill", "skills"],
		[summary.toolSources, "tool source", "tool sources"],
		[summary.inboundSources, "inbound source", "inbound sources"],
		[summary.files, "file", "files"],
	];
}

/** "Dec 4 · 6:01 PM": a day and its time, the system's way. */
function when(ms: number): string {
	return `${shortDate(ms)} · ${clockTime(ms)}`;
}

/** "Since Dec 4". */
function since(ms: number): string {
	return `Since ${shortDate(ms)}`;
}

/** A file's name from its path. */
function fileName(path: string): string {
	return path.split(/[\\/]/).pop() ?? path;
}

/**
 * A long file name cut in its middle, so both its start (whose backup) and
 * its end (when, and the extension) stay readable; the whole is its tooltip.
 */
export function middle(name: string, keep = 46): string {
	if (name.length <= keep) return name;
	const head = Math.ceil((keep - 1) / 2);
	const tail = keep - 1 - head;
	return `${name.slice(0, head)}…${name.slice(name.length - tail)}`;
}

function message(error: unknown): string {
	return error instanceof Error ? error.message : String(error);
}

/** Whether the open desk's backups are made through this window: a desktop window on this computer's own desk. */
export function backsUpHere(kind: "local" | "remote" | undefined): boolean {
	return isDesktop() && kind !== "remote";
}
