import { useEffect, useState, useSyncExternalStore } from "react";
import { isWorking } from "./activity";
import { wireFor } from "./desks";
import type { HarnessUpdate, HarnessUpdates } from "./generated/contract";
import type { UpdateStatus } from "./native";
import type { RosterEntry } from "./wire";

/**
 * What the window knows of updates: Hotline's own (the shell's updater,
 * `native.ts`) and the agent harnesses each desk runs (the desk's
 * `harness.updates`). The rail's notice and Settings › Updates read the same
 * harness rows from here, so an update started in one shows in the other.
 *
 * The desk checks the registries itself, at most once in six hours: asking
 * it for the rows (`harness.updates`) starts a check when the last one is
 * that old, and answers at once with what it knew. So the window asks at
 * launch and again six hours after each check, and while a check it started
 * is running, re-reads the rows every few seconds until it ends. Nothing
 * here reaches a registry; the desk's gate is the only cadence.
 */

/** The desk's own cadence (driver/acp/updates.rs, CHECK_EVERY_MS). */
const CHECK_EVERY = 6 * 60 * 60 * 1000;
/** A minute past the desk's six hours, so the desk finds the check due. */
const PAST_DUE = 60 * 1000;
/** While a check runs: re-read the rows this often, at most this many times. */
const READ_EVERY = 5_000;
const READS = 36;

type Harnesses = {
	updates: HarnessUpdates | null;
	/** Harnesses whose Update waits for the teammates on them to stop working. */
	waiting: readonly string[];
	/** Harnesses this window updated, whose outcome is shown wherever it is. */
	ran: readonly string[];
	/** The desk's teammates, for who uses each harness and who is working. */
	roster: readonly RosterEntry[];
};

const EMPTY: Harnesses = { updates: null, waiting: [], ran: [], roster: [] };
const desks = new Map<string, Harnesses>();
const listeners = new Set<() => void>();

const of = (deskId: string) => desks.get(deskId) ?? EMPTY;
function put(deskId: string, change: (was: Harnesses) => Harnesses) {
	desks.set(deskId, change(of(deskId)));
	for (const listener of listeners) listener();
}
function putRow(deskId: string, row: HarnessUpdate) {
	put(deskId, (was) =>
		was.updates === null
			? was
			: { ...was, updates: { ...was.updates, harnesses: was.updates.harnesses.map((one) => (one.backendId === row.backendId ? row : one)) } },
	);
}

/** The harness rows of one desk, as last read, with the window's own waits. */
export function useHarnesses(deskId: string): Harnesses {
	return useSyncExternalStore(
		(listener) => {
			listeners.add(listener);
			return () => listeners.delete(listener);
		},
		() => of(deskId),
	);
}

/** Forgets every desk's rows (tests). */
export function forgetHarnesses() {
	desks.clear();
	for (const listener of listeners) listener();
}

/** Reads the desk's rows as it last checked them; a desk whose check is due starts one. */
export async function readHarnesses(deskId: string): Promise<HarnessUpdates> {
	const updates = await wireFor(deskId).command("harness.updates", {});
	put(deskId, (was) => ({ ...was, updates }));
	return updates;
}

/** Checks every harness now (Settings' Check now), and answers when done. */
export async function checkHarnesses(deskId: string): Promise<HarnessUpdates> {
	const updates = await wireFor(deskId).command("harness.updates.check", {});
	put(deskId, (was) => ({ ...was, updates }));
	return updates;
}

const checking = (updates: HarnessUpdates) => updates.checkedAt === undefined || updates.harnesses.some((one) => one.state === "checking");

/**
 * Keeps one desk's rows current while the window is open: read as soon as
 * the desk's connection opens (and again after a reconnect), re-read while a
 * check the desk started runs, and again when its six hours are up. A desk
 * that refuses (a companion seat, an old desk) is left alone until then.
 */
function watchHarnesses(deskId: string): () => void {
	let gone = false;
	let timer: ReturnType<typeof setTimeout> | undefined;
	// Each opening starts a fresh round; an older round's reads stop scheduling.
	let round = 0;
	const later = (mine: number, ms: number, then: () => void) => {
		if (!gone && mine === round) timer = setTimeout(then, ms);
	};
	const read = async (mine: number, reads: number) => {
		let updates: HarnessUpdates;
		try {
			updates = await readHarnesses(deskId);
		} catch {
			later(mine, CHECK_EVERY, () => void read(mine, 0));
			return;
		}
		if (checking(updates) && reads < READS) {
			later(mine, READ_EVERY, () => void read(mine, reads + 1));
			return;
		}
		const since = updates.checkedAt === undefined ? CHECK_EVERY : Date.now() - updates.checkedAt;
		later(mine, Math.max(PAST_DUE, CHECK_EVERY - since + PAST_DUE), () => void read(mine, 0));
	};
	const stop = wireFor(deskId).onConnection((state) => {
		if (state !== "open" || gone) return;
		if (timer !== undefined) clearTimeout(timer);
		round += 1;
		void read(round, 0);
	});
	return () => {
		gone = true;
		stop();
		if (timer !== undefined) clearTimeout(timer);
	};
}

/** The teammates on a harness. */
export function usersOf(roster: readonly RosterEntry[], backendId: string): RosterEntry[] {
	return roster.filter((entry) => entry.persona.backendId === backendId);
}

/** The names of those working now, in the roster's order. */
export function workingNames(roster: readonly RosterEntry[]): string[] {
	return roster.filter((entry) => isWorking(entry.session)).map((entry) => entry.persona.name);
}

async function runUpdate(deskId: string, harness: HarnessUpdate) {
	const { detail: _detail, ...rest } = harness;
	put(deskId, (was) => ({ ...was, ran: was.ran.includes(harness.backendId) ? was.ran : [...was.ran, harness.backendId] }));
	putRow(deskId, { ...rest, state: "updating", canUpdate: false });
	try {
		putRow(deskId, await wireFor(deskId).command("harness.update", { backendId: harness.backendId }));
	} catch (error) {
		putRow(deskId, { ...harness, state: "failed", detail: error instanceof Error ? error.message : String(error) });
	}
}

/**
 * Updates one harness: at once if none of the teammates on it is working,
 * else when none is. A running session keeps the version it started with;
 * its teammate gets the new one at its next start, so nothing is restarted.
 */
export function requestHarnessUpdate(deskId: string, harness: HarnessUpdate) {
	const desk = of(deskId);
	if (workingNames(usersOf(desk.roster, harness.backendId)).length === 0) {
		void runUpdate(deskId, harness);
		return;
	}
	put(deskId, (was) => ({ ...was, waiting: [...was.waiting.filter((id) => id !== harness.backendId), harness.backendId] }));
}

/** Gives up waiting to update a harness. */
export function cancelHarnessWait(deskId: string, backendId: string) {
	put(deskId, (was) => ({ ...was, waiting: was.waiting.filter((id) => id !== backendId) }));
}

/** The desk's roster moved: says who uses what, and runs any update whose teammates have stopped. */
export function noteHarnessRoster(deskId: string, roster: readonly RosterEntry[]) {
	put(deskId, (was) => ({ ...was, roster }));
	const desk = of(deskId);
	for (const backendId of desk.waiting) {
		if (workingNames(usersOf(roster, backendId)).length > 0) continue;
		const harness = desk.updates?.harnesses.find((one) => one.backendId === backendId);
		cancelHarnessWait(deskId, backendId);
		if (harness !== undefined) void runUpdate(deskId, harness);
	}
}

/** "Goldie", "Goldie and Huck", "Goldie, Huck and Quill". */
export function namesWords(names: readonly string[]): string {
	if (names.length <= 1) return names[0] ?? "";
	return `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;
}

/** "Restarts when Goldie is idle"; with no one named, the teammates. */
export function whenIdle(verb: string, names: readonly string[]): string {
	return names.length === 0 ? `${verb} when teammates are idle` : `${verb} when ${namesWords(names)} ${names.length === 1 ? "is" : "are"} idle`;
}

/* ------------------------------------------------------------------ the rail's notice */

/** One row of the open list. */
export type NoticeRow =
	| { kind: "hotline"; key: "hotline"; version: string; status: UpdateStatus }
	| {
			kind: "agent";
			key: string;
			version: string;
			harness: HarnessUpdate;
			/** The teammates on it, and those of them working now. */
			users: string[];
			working: string[];
			waiting: boolean;
			ran: boolean;
	  };

/** Whether a row still asks something of the person; an agent updated has nothing left to ask. */
export const pending = (row: NoticeRow) => !(row.kind === "agent" && row.harness.state === "updated");

/**
 * The rows: Hotline when a newer version is offered, and each harness that
 * a teammate on this desk uses and that is behind, being updated, or was
 * updated here. A harness no teammate uses stays in Settings.
 */
export function noticeRows(status: UpdateStatus | null, harnesses: Harnesses): NoticeRow[] {
	const rows: NoticeRow[] = [];
	if (status !== null && status.disabledReason === null && status.available !== null) {
		rows.push({ kind: "hotline", key: "hotline", version: status.available.version, status });
	}
	for (const harness of harnesses.updates?.harnesses ?? []) {
		const on = usersOf(harnesses.roster, harness.backendId);
		if (on.length === 0) continue;
		const users = on.map((entry) => entry.persona.name);
		const waiting = harnesses.waiting.includes(harness.backendId);
		const ran = harnesses.ran.includes(harness.backendId);
		const shown =
			waiting ||
			(harness.state === "available" && harness.canUpdate) ||
			harness.state === "updating" ||
			(ran && (harness.state === "updated" || harness.state === "failed"));
		if (!shown) continue;
		rows.push({ kind: "agent", key: harness.backendId, version: harness.latest ?? harness.version ?? "", harness, users, working: workingNames(on), waiting, ran });
	}
	return rows;
}

/** "1 update available", "2 updates available"; with none left, what was done. */
export function countWords(count: number): string {
	return count === 0 ? "Updated" : `${count} update${count === 1 ? "" : "s"} available`;
}

/** What "Not now" put away: each row's key and the version it was offering. */
export type NotNow = Record<string, string>;

/**
 * Whether the notice stands: a row still asking, not every one of them put
 * away at the version it offers now. Something newer brings it back. Rows
 * already done are shown only while the list is open.
 */
export function noticeShown(rows: readonly NoticeRow[], notNow: NotNow, open: boolean): boolean {
	const asking = rows.filter(pending);
	if (asking.some((row) => notNow[row.key] !== row.version)) return true;
	return open && asking.length === 0 && rows.length > 0;
}

/** Puts every row away at the version it offers. */
function putAway(rows: readonly NoticeRow[]): NotNow {
	return Object.fromEntries(rows.map((row) => [row.key, row.version]));
}

const NOT_NOW = "hotline.updates.notNow";
const OPEN = "hotline.updates.open";

function readNotNow(): NotNow {
	try {
		const parsed: unknown = JSON.parse(localStorage.getItem(NOT_NOW) ?? "{}");
		return typeof parsed === "object" && parsed !== null ? (parsed as NotNow) : {};
	} catch {
		return {};
	}
}
function keep(key: string, value: string) {
	try {
		localStorage.setItem(key, value);
	} catch {
		// Private mode: kept for this run only.
	}
}

/** The list's open or folded state, remembered by this window. */
export function useNoticeOpen(): [boolean, (open: boolean) => void] {
	const [open, setOpen] = useState(() => {
		try {
			return localStorage.getItem(OPEN) === "1";
		} catch {
			return false;
		}
	});
	return [
		open,
		(next) => {
			keep(OPEN, next ? "1" : "0");
			setOpen(next);
		},
	];
}

/** What "Not now" has put away, remembered by this window. */
export function useNotNow(): [NotNow, (rows: readonly NoticeRow[]) => void] {
	const [notNow, setNotNow] = useState(readNotNow);
	return [
		notNow,
		(rows) => {
			const next = putAway(rows);
			keep(NOT_NOW, JSON.stringify(next));
			setNotNow(next);
		},
	];
}

/**
 * Runs the desk's harness rows in the background for the desk on screen,
 * and tells the store its roster, so "Used by" names the right teammates
 * and an update waiting on them runs when they stop.
 */
export function useHarnessWatch(deskId: string | null, roster: readonly RosterEntry[]) {
	useEffect(() => (deskId === null ? undefined : watchHarnesses(deskId)), [deskId]);
	useEffect(() => {
		if (deskId !== null) noteHarnessRoster(deskId, roster);
	}, [deskId, roster]);
}
