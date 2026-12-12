import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ChevronDownIcon, CloseIcon } from "../icons";
import { cancelUpdate, downloadUpdate, restartUpdate, watchUpdates, type UpdateStatus } from "../native";
import { HotlineMark } from "../ui/HotlineMark";
import { harnessMark, Mark } from "../ui/Mark";
import {
	cancelHarnessWait,
	lineWords,
	noticeRows,
	noticeShown,
	pending,
	requestHarnessUpdate,
	useHarnesses,
	useHarnessWatch,
	useNoticeOpen,
	useNotNow,
	whenIdle,
	workingNames,
	type NoticeRow,
} from "../updates";
import type { RosterEntry } from "../wire";

/**
 * Updates at the foot of the rail, just above its bar: one quiet line when
 * there is something to update ("2 updates available"), which opens upward
 * into a list where each update is done from its own row. Hotline's own
 * downloads first and restarts when the person says so, and then only once
 * no teammate is working; an agent's runs once its teammates are idle, and
 * they pick it up at their next start. "Not now" puts the line away until
 * something newer is offered.
 */
export type RailUpdatesModel = {
	deskId: string | null;
	rows: NoticeRow[];
	/** Rows still asking something of the person. */
	count: number;
	shown: boolean;
	open: boolean;
	setOpen(open: boolean): void;
	notNow(): void;
	/** Who holds a Hotline restart back: the local desk's working teammates. */
	restartWaitsOn: string[];
};

/** The window's updates for the rail and the title bar's key, run once, in the main window. */
export function useRailUpdates(
	on: boolean,
	deskId: string | null,
	roster: readonly RosterEntry[],
	localRoster: readonly RosterEntry[],
	showLocalNames = true,
): RailUpdatesModel {
	const [status, setStatus] = useState<UpdateStatus | null>(null);
	useEffect(() => (on ? watchUpdates(setStatus, () => setStatus(null)) : undefined), [on]);
	useHarnessWatch(on ? deskId : null, roster);
	const harnesses = useHarnesses(deskId ?? "");
	const rows = noticeRows(status, harnesses);
	const [open, setOpen] = useNoticeOpen();
	const [notNow, putAway] = useNotNow();
	return {
		deskId,
		rows,
		count: rows.filter(pending).length,
		shown: noticeShown(rows, notNow),
		open,
		setOpen,
		notNow: () => putAway(rows),
		restartWaitsOn: showLocalNames ? workingNames(localRoster) : [],
	};
}

/** The line, or the open list, above the rail's bar; in the faces-only rail, a key that opens it beside the rail. */
export function RailUpdates({ model, compact }: { model: RailUpdatesModel; compact: boolean }) {
	if (!model.shown) return null;
	return compact ? <UpdatesKey model={model} /> : <UpdatesNotice model={model} />;
}

function UpdatesNotice({ model }: { model: RailUpdatesModel }) {
	const { open } = model;
	return (
		<section className="rail-updates" data-open={open || undefined} aria-label="Updates">
			<UpdatesLine model={model} />
			{open && <UpdatesList model={model} />}
		</section>
	);
}

/** Dot, count, the chevron that opens or folds the list, and Not now. */
function UpdatesLine({ model, onToggle }: { model: RailUpdatesModel; onToggle?: () => void }) {
	const { open } = model;
	return (
		<div className="rail-updates-line">
			<button
				type="button"
				className="rail-updates-toggle"
				aria-expanded={open}
				onClick={onToggle ?? (() => model.setOpen(!open))}
			>
				<span className="rail-updates-slot" aria-hidden="true">
					<span className="rail-updates-dot" />
				</span>
				<span className="rail-updates-words">{lineWords(model.rows)}</span>
				<ChevronDownIcon className="rail-updates-chevron" />
			</button>
			<button type="button" className="control btn-icon rail-updates-x" title="Not now" aria-label="Not now" onClick={model.notNow}>
				<CloseIcon />
			</button>
		</div>
	);
}

function UpdatesList({ model }: { model: RailUpdatesModel }) {
	return (
		<ul className="rail-updates-list" aria-label="Available updates">
			{model.rows.map((row) =>
				row.kind === "hotline" ? (
					<HotlineRow key={row.key} row={row} waitsOn={model.restartWaitsOn} />
				) : (
					<AgentRow key={row.key} row={row} deskId={model.deskId ?? ""} />
				),
			)}
		</ul>
	);
}

/** The updater's refusal as one line: its few words, and what refused behind them. */
function problemWords(problem: unknown): string {
	if (typeof problem === "object" && problem !== null && "message" in problem && typeof problem.message === "string") {
		const detail = "detail" in problem && typeof problem.detail === "string" ? problem.detail : "";
		return detail === "" ? problem.message : `${problem.message}: ${detail}`;
	}
	return String(problem);
}

/**
 * Hotline's row. Update downloads in place; Restart installs and restarts,
 * at once with no teammate working, else when none is (the shell waits on
 * the room, `updater.rs`). A wait or a download can be cancelled.
 */
function HotlineRow({ row, waitsOn }: { row: Extract<NoticeRow, { kind: "hotline" }>; waitsOn: string[] }) {
	const { status, version } = row;
	// Refusals are said only after this window asked for something: a
	// background check that failed is not the person's business here.
	const [tried, setTried] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	// The phase a press was made in: its key stays away until the updater
	// moves on or the command answers, so nothing is asked for twice.
	const [pressedIn, setPressedIn] = useState<UpdateStatus["phase"] | null>(null);
	// Held at once, before the row draws again: a second click in the same moment does nothing.
	const pressing = useRef(false);
	const act = (action: () => Promise<void>) => {
		if (pressing.current) return;
		pressing.current = true;
		setTried(true);
		setRefusal(null);
		setPressedIn(status.phase);
		void action()
			.catch((error: unknown) => setRefusal(problemWords(error)))
			.finally(() => {
				pressing.current = false;
				setPressedIn(null);
			});
	};
	const problem = refusal ?? (tried && status.error !== null ? problemWords(status.error) : null);
	const percent = status.total ? Math.min(100, Math.floor((status.downloaded / status.total) * 100)) : null;
	let line: string;
	let action: { label: string; run(): void } | null = null;
	switch (status.phase) {
		case "checking":
			line = tried ? "Downloading…" : `${status.current} → ${version}`;
			break;
		case "downloading":
			line = percent === null ? "Downloading…" : `Downloading… ${percent}%`;
			action = { label: "Cancel", run: () => act(cancelUpdate) };
			break;
		case "ready":
			line = problem ?? "Downloaded";
			action = { label: "Restart", run: () => act(restartUpdate) };
			break;
		case "waiting":
			line = whenIdle("Restarts", waitsOn);
			action = { label: "Cancel", run: () => act(cancelUpdate) };
			break;
		case "installing":
			line = "Installing…";
			break;
		case "restarting":
			line = "Restarting…";
			break;
		default:
			line = problem ?? `${status.current} → ${version}`;
			action = { label: "Update", run: () => act(() => downloadUpdate(version)) };
	}
	if (pressedIn === status.phase) {
		action = null;
		if (status.phase === "idle") line = "Downloading…";
	}
	return (
		<UpdateRow
			label={`Hotline ${version}`}
			mark={<HotlineMark width={16} plain />}
			name={`Hotline ${version}`}
			line={line}
			failed={problem !== null && line === problem}
			action={action}
		/>
	);
}

/**
 * An agent harness's row. Update runs the desk's own update for it once
 * none of its teammates is working; a running session keeps its version
 * until its next start, so nothing is restarted.
 */
function AgentRow({ row, deskId }: { row: Extract<NoticeRow, { kind: "agent" }>; deskId: string }) {
	const { harness, users, phase } = row;
	const update = (label: string) => ({ label, run: () => requestHarnessUpdate(deskId, harness) });
	let name = harness.name;
	let versions: string | undefined = [harness.version, harness.latest].filter(Boolean).join(" → ") || undefined;
	let line = `Used by ${users.join(", ")}`;
	let action: { label: string; run(): void } | null = null;
	let state: string | undefined;
	switch (phase) {
		case "waiting":
			line = whenIdle("Updates", row.working);
			action = { label: "Cancel", run: () => cancelHarnessWait(deskId, harness.backendId) };
			break;
		case "updating":
			state = "Updating…";
			break;
		case "updated":
			// Done: nothing to press, and the row goes after its beat.
			name = `${harness.name}${harness.version ? ` ${harness.version}` : ""} · Updated`;
			versions = undefined;
			line = "Teammates pick it up on their next start";
			break;
		case "stale":
			line = `Still ${row.before ?? harness.version ?? "the same version"} after updating`;
			action = update("Retry");
			break;
		case "failed":
			line = harness.detail ?? "Update failed";
			if (harness.canUpdate) action = update("Retry");
			break;
		default:
			// Another program with its own sign-in: a switch, not an update.
			action = update(harness.switchTo ? "Switch" : "Update");
	}
	return (
		<UpdateRow
			label={harness.name}
			mark={<Mark id={harnessMark(harness.backendId)} size={16} />}
			name={name}
			{...(versions !== undefined ? { versions } : {})}
			line={line}
			failed={phase === "failed" || phase === "stale"}
			action={action}
			{...(state !== undefined ? { state } : {})}
		/>
	);
}

function UpdateRow({
	label,
	mark,
	name,
	line,
	failed,
	action,
	state,
	versions,
}: {
	label: string;
	mark: ReactNode;
	name: ReactNode;
	line: string;
	failed: boolean;
	action: { label: string; run(): void } | null;
	/** Where the action would be, words instead of a button: Updating…, Updated. */
	state?: string;
	/** An agent's "installed → newest", on a line of its own under the name. */
	versions?: string;
}) {
	return (
		<li className="rail-updates-row" aria-label={label}>
			<span className="rail-updates-slot" aria-hidden="true">
				{mark}
			</span>
			<span className="min-w-0 flex-1">
				{/* The action stands on the name's line, so the quiet lines under it have the row's width. */}
				<span className="rail-updates-head">
					<span className="rail-updates-name">{name}</span>
					{action !== null ? (
						<button type="button" className="rail-updates-act" onClick={action.run}>
							{action.label}
						</button>
					) : (
						state !== undefined && <span className="rail-updates-state">{state}</span>
					)}
				</span>
				{versions !== undefined && <span className="rail-updates-sub">{versions}</span>}
				<span className="rail-updates-sub" data-failed={failed || undefined} role={failed ? "status" : undefined}>
					{line}
				</span>
			</span>
		</li>
	);
}

/**
 * The faces-only rail's key: the dot and the count above the bar. It opens
 * the same list beside the rail, held to the key and kept in the window.
 */
function UpdatesKey({ model }: { model: RailUpdatesModel }) {
	const [open, setOpen] = useState(false);
	const key = useRef<HTMLButtonElement>(null);
	const card = useRef<HTMLDivElement>(null);
	const [place, setPlace] = useState<{ left: number; top: number } | null>(null);
	useLayoutEffect(() => {
		if (!open) return;
		const fit = () => {
			const at = key.current?.getBoundingClientRect();
			const box = card.current?.getBoundingClientRect();
			if (at === undefined || box === undefined) return;
			const rail = key.current?.closest(".rail")?.getBoundingClientRect();
			const left = Math.min((rail?.right ?? at.right) + 8, window.innerWidth - box.width - 8);
			const top = Math.max(8, Math.min(at.bottom - box.height, window.innerHeight - box.height - 8));
			setPlace({ left: Math.max(8, left), top });
		};
		fit();
		const sized = new window.ResizeObserver(fit);
		if (card.current !== null) sized.observe(card.current);
		window.addEventListener("resize", fit);
		return () => {
			sized.disconnect();
			window.removeEventListener("resize", fit);
		};
	}, [open]);
	useEffect(() => {
		if (!open) return;
		const away = (event: PointerEvent) => {
			const target = event.target as Node;
			if (!card.current?.contains(target) && !key.current?.contains(target)) setOpen(false);
		};
		const onKey = (event: KeyboardEvent) => {
			if (event.key === "Escape") {
				setOpen(false);
				key.current?.focus();
			}
		};
		document.addEventListener("pointerdown", away);
		document.addEventListener("keydown", onKey);
		return () => {
			document.removeEventListener("pointerdown", away);
			document.removeEventListener("keydown", onKey);
		};
	}, [open]);
	const words = lineWords(model.rows);
	return (
		<>
			<button
				ref={key}
				type="button"
				className="rail-updates-key"
				aria-label={words}
				aria-expanded={open}
				title={`${model.count} update${model.count === 1 ? "" : "s"}`}
				onClick={() => setOpen(!open)}
			>
				{model.count}
				<span className="rail-updates-key-dot" aria-hidden="true" />
			</button>
			{open && (
				<div
					ref={card}
					className="rail-updates rail-updates-beside"
					data-open
					role="dialog"
					aria-label="Updates"
					style={place === null ? { visibility: "hidden" } : { left: place.left, top: place.top }}
				>
					<UpdatesLine model={{ ...model, open: true }} onToggle={() => setOpen(false)} />
					<UpdatesList model={model} />
				</div>
			)}
		</>
	);
}
