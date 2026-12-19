import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState, useSyncExternalStore } from "react";
import { listen } from "@tauri-apps/api/event";
import { Wire, wire } from "./wire";
import { chatWindow } from "./chatWindow";

/**
 * The desks this window can show: the one on this computer, if there is
 * one, and any remote desk it is paired with (BRO-145). The shell says
 * which, as `window.__hotlineDesks`; a shell from before remote desks sets
 * only `__hotlineDesk`, and that one is the local desk.
 *
 * Every desk is reached the same way, a WebSocket speaking the wire
 * contract at `origin` with `token`: the local Door, or the loopback bridge
 * the shell keeps open to a remote desk. So a desk is only an endpoint and
 * a name, and the window never needs to know which kind it is talking to
 * except to say so.
 *
 * One desk is active: the desk of the teammate on screen, whose settings
 * and computers the window shows. The rest of the window's code talks to
 * "the desk" and reaches the active one (see `wire` in wire.ts); opening a
 * teammate on another desk makes that desk active and remounts what is on
 * screen, so nothing keeps talking to the one left behind. The rail is not
 * the active desk's: it lists all the teammates in the active Space (spaces.ts).
 */
type DeskKind = "local" | "remote";

/**
 * How a remote desk's bridge is doing. A local desk is always reachable while the window runs.
 * `outdated`: the desk said it is on 0.52 or older, which this window keeps listed and does not open
 * (task-606, version floor); it opens by itself once that desk is updated.
 * `notAdmitted`: a member desk of this desk's Space that turned this desk's key away without saying it
 * was removed; it has not accepted this desk yet, and is dialled again until it does.
 */
type DeskState = "connecting" | "open" | "unreachable" | "revoked" | "outdated" | "notAdmitted";

export type Desk = {
	id: string;
	name: string;
	kind: DeskKind;
	/** The key the shell opens a remote desk under. A Space member is reached through this row only when its own key is this one. */
	key?: string;
	/** This row uses an explicit desktop pairing, independent of Space membership. */
	paired?: boolean;
	origin: string;
	token: string;
	state?: DeskState;
	/** Why a remote desk can't be reached from here, when the shell knows: its bridge would not start. */
	error?: string;
	/** True when this desk is below the soft version floor (M2); the bridge stays open so the person can inspect and update it. */
	outdated?: boolean;
	needsUpdate?: boolean;
};

declare global {
	interface Window {
		__hotlineDesks?: Desk[];
	}
}

/** The id the local desk goes by, so a choice of it survives restarts. */
export const LOCAL_DESK = "local";
const ACTIVE_KEY = "hotline.desk.active";

/* Read lazily and guarded: tests import this module before a DOM exists.
 * A chat in a window of its own starts on its teammate's desk and keeps any
 * change to itself. */
const saved = {
	get: () => chatWindow?.deskId ?? (typeof localStorage === "undefined" ? null : localStorage.getItem(ACTIVE_KEY)),
	set: (id: string) => {
		if (chatWindow === null && typeof localStorage !== "undefined") localStorage.setItem(ACTIVE_KEY, id);
	},
};

function initial(): Desk[] {
	if (typeof window === "undefined") return [];
	const listed = window.__hotlineDesks;
	if (listed !== undefined && listed.length > 0) return listed;
	const local = window.__hotlineDesk;
	return local ? [{ id: LOCAL_DESK, name: "This computer", kind: "local", origin: local.origin, token: local.token }] : [];
}

let desks: Desk[] = initial();
let active: string | null = pick(saved.get());
const listeners = new Set<() => void>();
const wires = new Map<string, Wire>();

/** The remembered desk if it is still here, else the local one, else the first. */
function pick(wanted: string | null): string | null {
	if (chatWindow && !desks.some((desk) => desk.id === chatWindow?.deskId)) return null;
	if (wanted !== null && desks.some((desk) => desk.id === wanted)) return wanted;
	return desks.find((desk) => desk.kind === "local")?.id ?? desks[0]?.id ?? null;
}

function changed() {
	for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
	listeners.add(listener);
	return () => listeners.delete(listener);
}

/** The connection to one desk, made on first use and kept for the window's life. */
export function wireFor(deskId: string): Wire {
	let one = wires.get(deskId);
	if (one === undefined) {
		const desk = desks.find((candidate) => candidate.id === deskId);
		if (desk === undefined) throw new Error(`No desk ${deskId} in this window.`);
		one = new Wire({ origin: desk.origin, token: desk.token });
		// A desk that no longer pairs with this computer refuses every dial: its connection
		// is made closed, so nothing dials it every few seconds (security review L3).
		if (desk.state === "revoked") one.close();
		wires.set(deskId, one);
	}
	return one;
}

/** Capture before awaiting a picker, upload or session start. Those can all
 * finish after the person switches away; the live facade would follow them. */
export function deskWire() {
	return active === null ? wire : wireFor(active);
}

/** A key of this window's, per desk. The local desk keeps the plain key it always had. */
export function deskKey(key: string, deskId: string | null = active): string {
	return deskId === null || deskId === LOCAL_DESK ? key : `${key}:${deskId}`;
}

export function allDesks(): Desk[] {
	return desks;
}

export function activeDeskId(): string | null {
	return active;
}

/**
 * A desk asked for before the shell's list has it. Pairing answers with the
 * new desk's id on one channel and announces the list on another, and nothing
 * orders them: a window that switched only if the list came first would stay
 * on the empty local desk it was paired from (BRO-151). The next list settles
 * it either way.
 */
let awaited: string | null = null;

export function setActiveDesk(deskId: string) {
	if (deskId === active || chatWindow !== null) return;
	if (!desks.some((desk) => desk.id === deskId)) {
		awaited = deskId;
		return;
	}
	awaited = null;
	active = deskId;
	saved.set(deskId);
	changed();
}

/**
 * The shell's new list: a desk paired, removed, or a bridge's state moved.
 * A desk whose endpoint changed gets a fresh connection; one that left is
 * closed. If the active desk left, another one takes its place.
 */
export function replaceDesks(next: Desk[]) {
	for (const [id, one] of wires) {
		const now = next.find((desk) => desk.id === id);
		const before = desks.find((desk) => desk.id === id);
		const unpaired = (now?.state === "revoked") !== (before?.state === "revoked");
		if (now === undefined || before === undefined || now.key !== before.key || now.origin !== before.origin || now.token !== before.token || unpaired) {
			one.close();
			wires.delete(id);
		}
	}
	desks = next;
	// The first list after the request is the one that answers it; one that
	// still lacks the desk means it is not coming, and the ask lapses.
	const wanted = awaited;
	awaited = null;
	if (wanted !== null && next.some((desk) => desk.id === wanted)) {
		active = wanted;
		saved.set(wanted);
	} else {
		// The person's choice, once it is back in the list (a reload that began
		// with a stale one fell back to another desk meanwhile).
		active = pick(saved.get() ?? active);
	}
	changed();
}

/** Where an earlier build kept the one computer the rail was narrowed to. */
const FILTER_KEY = "hotline.rail.desk";

/** Kept for callers of the old filter: it only forgets what an earlier build stored. */
export function setDeskFilter(_deskId: string | null) {
	try {
		localStorage.removeItem(FILTER_KEY);
	} catch {
		// Private mode: nothing was kept.
	}
	changed();
}

/**
 * The rail is one list of every computer's teammates, as the phone's is
 * (owner, 2026-12-01): nothing narrows it to one computer any more, so the
 * filter is always none. A choice kept by an earlier build is ignored.
 */
export function deskFilter(): string | null {
	return null;
}

export function useDeskFilter(): string | null {
	return useSyncExternalStore(subscribe, deskFilter);
}

/** Hears every change to the list: a desk paired, removed, or its bridge's state moved. */
export function watchDesks(listener: () => void): () => void {
	return subscribe(listener);
}

export function useDesks(): Desk[] {
	return useSyncExternalStore(subscribe, () => desks);
}

/** A paired desk needs an authenticated hello. A bridge alone can be open even while the desk is unreachable. */
export function useConnectedRemotes(desks: Desk[]) {
	const [ready, setReady] = useState<Set<Wire>>(new Set());
	useEffect(() => {
		const open = new Set<Wire>();
		const stops = desks.filter((desk) => desk.kind === "remote" && desk.state === "open").map((desk) => {
			const remote = wireFor(desk.id);
			return remote.onConnection((state) => {
				if (state === "open") open.add(remote);
				else open.delete(remote);
				setReady(new Set(open));
			});
		});
		return () => { for (const stop of stops) stop(); };
	}, [desks]);
	return desks.filter((desk) => desk.kind === "remote" && desk.state === "open" && ready.has(wireFor(desk.id)));
}

export function useActiveDesk(): Desk | null {
	return useSyncExternalStore(subscribe, () => desks.find((desk) => desk.id === active) ?? null);
}

/* The shell sends the whole list again whenever a desk is paired or
 * forgotten, or a bridge's state moves. Outside the shell there is no event. */
if (typeof window !== "undefined" && window.__hotlineDesk !== undefined) {
	void listen<Desk[]>("hotline://desks", (event) => replaceDesks(event.payload)).catch(() => {});
	// The list injected when the window was made is stale after a reload.
	void invoke<Desk[]>("desk_list").then(replaceDesks, () => {});
}
