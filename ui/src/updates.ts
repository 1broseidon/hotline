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

/**
 * How an update this window ran came out, read from the desk's list after it:
 * `updated`, shown for a beat and then gone; `stale`, the installer said
 * it was done but the version did not move (`before` is the one still
 * installed), shown with Retry until it is retried or a check moves it.
 */
export type Outcome = { kind: "updated" } | { kind: "stale"; before: string };

/** How long a finished update stays in the list saying so, before its row goes. */
export const timing = { beat: 4_000 };

type Harnesses = {
	updates: HarnessUpdates | null;
	/** Harnesses whose Update waits for the teammates on them to stop working. */
	waiting: readonly string[];
	/** Harnesses this window updated, whose outcome is shown wherever it is. */
	ran: readonly string[];
	/** Each finished update's outcome, while it is shown. */
	outcomes: Readonly<Record<string, Outcome>>;
	/** The desk's teammates, for who uses each harness and who is working. */
	roster: readonly RosterEntry[];
};

const EMPTY: Harnesses = { updates: null, waiting: [], ran: [], outcomes: {}, roster: [] };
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

function setOutcome(deskId: string, backendId: string, outcome: Outcome | null) {
	put(deskId, (was) => {
		const { [backendId]: _gone, ...rest } = was.outcomes;
		return { ...was, outcomes: outcome === null ? rest : { ...rest, [backendId]: outcome } };
	});
}

/**
 * Whether an update came out as asked: the row read back from the desk
 * after it is no longer behind, or its installed version moved. A row
 * still behind at the very version it had is stale, whatever the
 * installer said.
 */
export function outcomeOf(before: string | undefined, after: HarnessUpdate): Outcome {
	const behind = after.latest !== undefined && after.latest !== after.version;
	return behind && before !== undefined && after.version === before ? { kind: "stale", before } : { kind: "updated" };
}

/** Whether a harness is being updated, or waits to be, so a second press does nothing. */
function underWay(deskId: string, backendId: string): boolean {
	const desk = of(deskId);
	return desk.waiting.includes(backendId) || desk.updates?.harnesses.some((one) => one.backendId === backendId && one.state === "updating") === true;
}

async function runUpdate(deskId: string, harness: HarnessUpdate) {
	const { detail: _detail, ...rest } = harness;
	put(deskId, (was) => ({ ...was, ran: was.ran.includes(harness.backendId) ? was.ran : [...was.ran, harness.backendId] }));
	setOutcome(deskId, harness.backendId, null);
	putRow(deskId, { ...rest, state: "updating", canUpdate: false });
	let done: HarnessUpdate;
	try {
		done = await wireFor(deskId).command("harness.update", { backendId: harness.backendId });
	} catch (error) {
		putRow(deskId, { ...harness, state: "failed", detail: error instanceof Error ? error.message : String(error) });
		return;
	}
	putRow(deskId, done);
	// The desk's list again, as it stands now, is what says whether it worked.
	let after = done;
	try {
		after = (await readHarnesses(deskId)).harnesses.find((one) => one.backendId === harness.backendId) ?? done;
	} catch {
		// Unread: the update's own answer stands.
	}
	const outcome = outcomeOf(harness.version, after);
	setOutcome(deskId, harness.backendId, outcome);
	if (outcome.kind === "updated") {
		setTimeout(() => {
			if (of(deskId).outcomes[harness.backendId]?.kind === "updated") setOutcome(deskId, harness.backendId, null);
		}, timing.beat);
	}
}

/**
 * Updates one harness: at once if none of the teammates on it is working,
 * else when none is. A running session keeps the version it started with;
 * its teammate gets the new one at its next start, so nothing is restarted.
 */
export function requestHarnessUpdate(deskId: string, harness: HarnessUpdate) {
	if (underWay(deskId, harness.backendId)) return;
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

/**
 * Where an agent's row stands in the list: behind and offered, waiting on
 * its teammates, running, done (for a beat), done but not moved, refused.
 */
type AgentPhase = "available" | "waiting" | "updating" | "updated" | "stale" | "failed";

/** One row of the open list. */
export type NoticeRow =
	| { kind: "hotline"; key: "hotline"; version: string; status: UpdateStatus }
	| {
			kind: "agent";
			key: string;
			version: string;
			harness: HarnessUpdate;
			phase: AgentPhase;
			/** The version still installed after a stale update. */
			before?: string;
			/** The teammates on it, and those of them working now. */
			users: string[];
			working: string[];
	  };

/** Whether a row still asks something of the person; one just updated asks nothing. */
export const pending = (row: NoticeRow) => !(row.kind === "agent" && row.phase === "updated");

/** Where a harness stands for the list, or null when it has no row there. */
function phaseOf(harness: HarnessUpdate, harnesses: Harnesses): { phase: AgentPhase; before?: string } | null {
	const id = harness.backendId;
	if (harnesses.waiting.includes(id)) return { phase: "waiting" };
	if (harness.state === "updating") return { phase: "updating" };
	const outcome = harnesses.outcomes[id];
	if (outcome?.kind === "updated") return { phase: "updated" };
	if (outcome?.kind === "stale") return { phase: "stale", before: outcome.before };
	if (harness.state === "failed" && harnesses.ran.includes(id)) return { phase: "failed" };
	// An update the desk has finished asks nothing more here, whatever part it
	// still counts as behind; its next check says so if one is.
	if (harness.state === "available" && harness.canUpdate) return { phase: "available" };
	return null;
}

/**
 * The rows: Hotline when a newer version is offered, and each harness that
 * a teammate on this desk uses and that is behind, being updated, or whose
 * update here has just finished. A harness no teammate uses stays in
 * Settings.
 */
export function noticeRows(status: UpdateStatus | null, harnesses: Harnesses): NoticeRow[] {
	const rows: NoticeRow[] = [];
	if (status !== null && status.disabledReason === null && status.available !== null) {
		rows.push({ kind: "hotline", key: "hotline", version: status.available.version, status });
	}
	for (const harness of harnesses.updates?.harnesses ?? []) {
		const on = usersOf(harnesses.roster, harness.backendId);
		if (on.length === 0) continue;
		const standing = phaseOf(harness, harnesses);
		if (standing === null) continue;
		rows.push({
			kind: "agent",
			key: harness.backendId,
			version: harness.latest ?? harness.version ?? "",
			harness,
			...standing,
			users: on.map((entry) => entry.persona.name),
			working: workingNames(on),
		});
	}
	return rows;
}

/**
 * The folded line: how many still wait, counting nothing already done; with
 * none waiting, what has just been updated ("Claude Code updated").
 */
export function lineWords(rows: readonly NoticeRow[]): string {
	const count = rows.filter(pending).length;
	if (count > 0) return `${count} update${count === 1 ? "" : "s"} available`;
	const done = rows.flatMap((row) => (row.kind === "agent" ? [row.harness.name] : []));
	return `${namesWords(done)} updated`;
}

/** What "Not now" put away: each row's key and the version it was offering. */
export type NotNow = Record<string, string>;

/**
 * Whether the notice stands: a row still asking that was not put away at the
 * version it offers now (something newer brings it back), or an update the
 * person just ran, for its beat. With nothing left it goes by itself.
 */
export function noticeShown(rows: readonly NoticeRow[], notNow: NotNow): boolean {
	return rows.some((row) => (pending(row) ? notNow[row.key] !== row.version : true));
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
