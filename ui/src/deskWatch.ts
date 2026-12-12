import { useMemo, useSyncExternalStore } from "react";
import { unreadOf } from "./components/Rail";
import { activeDeskId, allDesks, deskKey, LOCAL_DESK, watchDesks, wireFor } from "./desks";
import { spaceDesks, useSpaceDesks } from "./spaces";
import { retireOtherThreads } from "./tape";
import { noticeRoster } from "./notify";
import type { RosterEntry } from "./wire";

/**
 * The open desk folds its roster in App. Its peers feed the same rail.
 * Outside this Space only an owner waiting light and the local restart
 * interlock survive: no names, drafts, previews, toasts or tape watches.
 */
const SEEN_KEY = "hotline.rail.seen";

/** A desk being watched, and the endpoint it was watched at. */
type Watched = { stop(): void; roster: RosterEntry[]; endpoint: string; peer: boolean; waiting: boolean };

const watched = new Map<string, Watched>();
let waiting: string[] = [];
let counts: Record<string, number> = {};
let rosters: Record<string, RosterEntry[]> = {};
const listeners = new Set<() => void>();
const rosterListeners = new Set<() => void>();

function recount() {
	const next: Record<string, number> = {};
	for (const [deskId, one] of watched) {
		if (!one.peer) continue;
		// Nobody on a desk that is not on screen is being looked at, not even
		// the teammate it had open: a new line from them is unread too.
		next[deskId] = one.roster.filter((entry) => unreadOf(entry, null, seenOn(deskId))).length;
	}
	// Every roster event on a watched desk comes here; only a count that
	// moved is news to the windows reading them.
	const same = Object.keys(next).length === Object.keys(counts).length && Object.entries(next).every(([deskId, count]) => counts[deskId] === count);
	if (same) return;
	counts = next;
	for (const listener of listeners) listener();
}

function republish() {
	const next: Record<string, RosterEntry[]> = {};
	const needs: string[] = [];
	for (const [deskId, one] of watched) {
		if (one.peer || deskId === LOCAL_DESK) next[deskId] = one.roster;
		if (!one.peer && one.waiting) needs.push(deskId);
	}
	if (needs.join() !== waiting.join()) waiting = needs;
	rosters = next;
	for (const listener of rosterListeners) listener();
}

/** What this window has already shown of each teammate on a desk. */
export function seenOn(deskId: string): Record<string, number> {
	try {
		const parsed: unknown = JSON.parse(localStorage.getItem(deskKey(SEEN_KEY, deskId)) ?? "{}");
		return typeof parsed === "object" && parsed !== null ? (parsed as Record<string, number>) : {};
	} catch {
		return {};
	}
}

function watch(deskId: string, name: string, endpoint: string, peer: boolean): Watched {
	const one: Watched = { stop: () => {}, roster: peer ? cachedRoster(deskId) ?? [] : [], endpoint, peer, waiting: false };
	let stopped = false;
	const fold = (roster: RosterEntry[]) => {
		if (stopped || !spaceDesks().some((desk) => desk.id === deskId) || activeDeskId() === deskId) return;
		one.roster = roster;
		keepRoster(deskId, roster);
		noticeRoster(roster, { id: deskId, name });
		recount();
		republish();
	};
	const wire = wireFor(deskId);
	wire.connect();
	if (!peer) {
		// An inactive Space never feeds the team. Read only the owner seat's
		// roster, and retain just enough to clear a waiting light on removal.
		const waitingIds = new Set<string>();
		const update = (entry: RosterEntry) => {
			if (entry.waiting) waitingIds.add(entry.persona.id);
			else waitingIds.delete(entry.persona.id);
		};
		let linkWaiting = false;
		const publish = () => {
			const pending = waitingIds.size > 0 || linkWaiting;
			if (one.waiting === pending && deskId !== LOCAL_DESK) return;
			one.waiting = pending;
			republish();
		};
		let unsubscribe: (() => void) | undefined;
		const off = wire.onConnection((state) => {
			unsubscribe?.();
			unsubscribe = undefined;
			waitingIds.clear();
			linkWaiting = false;
			if (state !== "open" || !wire.can("agentSwitch")) {
				publish();
				return;
			}
			// A desk's communications approval has no teammate in the roster.
			// Keep only the bit; don't subscribe to another Space's room or
			// keep its link details. Ignore replies after a switch or reconnect.
			let closed = false;
			let timer: ReturnType<typeof setTimeout> | undefined;
			const checkLinks = async () => {
				if (!wire.can("deskLinks")) return;
				const links = await wire.command("desks.links", {}).catch(() => undefined);
				if (closed) return;
				if (Array.isArray(links)) {
					const next = links.some((link) => link.asked === true);
					if (linkWaiting !== next) {
						linkWaiting = next;
						publish();
					}
				}
				timer = setTimeout(checkLinks, 30_000);
			};
			void checkLinks();
			const stopRoster = wire.subscribe<RosterEntry>({ view: "roster" }, {
				snapshot: (entries) => {
					waitingIds.clear();
					for (const entry of entries) update(entry);
					if (deskId === LOCAL_DESK) one.roster = entries as RosterEntry[];
					publish();
				},
				event: (entry) => {
					update(entry);
					if (deskId === LOCAL_DESK) one.roster = [...one.roster.filter((e) => e.persona.id !== entry.persona.id), entry];
					publish();
				},
				removed: (id) => {
					waitingIds.delete(id);
					if (deskId === LOCAL_DESK) one.roster = one.roster.filter((e) => e.persona.id !== id);
					publish();
				},
			});
			unsubscribe = () => {
				closed = true;
				clearTimeout(timer);
				stopRoster();
			};
		});
		one.stop = () => { off(); unsubscribe?.(); };
		return one;
	}
	const unsubscribe = wire.subscribe<RosterEntry>(
		{ view: "roster" },
		{
			snapshot: (entries) => fold(entries as RosterEntry[]),
			event: (entry) => {
				const at = one.roster.findIndex((known) => known.persona.id === entry.persona.id);
				fold(at === -1 ? [...one.roster, entry] : one.roster.map((known, index) => (index === at ? entry : known)));
			},
			removed: (personaId) => fold(one.roster.filter((known) => known.persona.id !== personaId)),
		},
	);
	one.stop = () => { stopped = true; unsubscribe(); };
	return one;
}

/**
 * Watches every desk but the one on screen; called whenever either changes.
 * A desk coming on screen stops being watched here, since App folds it now,
 * and a desk reached at a new endpoint is watched again there: its old
 * connection was closed with the old endpoint.
 */
export function syncWatches(): void {
	const active = activeDeskId();
	const peers = new Set(spaceDesks().map((desk) => desk.id));
	retireOtherThreads(new Set(Array.from(peers, wireFor)));
	const wanted = new Map(allDesks().filter((desk) => desk.id !== active && desk.state !== "revoked" && desk.state !== "outdated").map((desk) => [desk.id, desk]));
	for (const [deskId, one] of watched) {
		const desk = wanted.get(deskId);
		if (desk === undefined || one.endpoint !== endpointOf(desk) || one.peer !== peers.has(deskId)) {
			one.stop();
			watched.delete(deskId);
		}
	}
	for (const [deskId, desk] of wanted) {
		if (!watched.has(deskId)) watched.set(deskId, watch(deskId, desk.name, endpointOf(desk), peers.has(deskId)));
	}
	recount();
	republish();
}

function endpointOf(desk: { origin: string; token: string }): string {
	return `${desk.origin} ${desk.token}`;
}

/** Filter during render too: the effect retiring old watches has not run yet. */
function usePeers<T>(values: Record<string, T>): Record<string, T> {
	const desks = useSpaceDesks();
	const active = activeDeskId();
	return useMemo(() => Object.fromEntries(Object.entries(values).filter(([id]) =>
		id !== active && desks.some((desk) => desk.id === id),
	)), [values, active, desks]);
}

function subscribe(listener: () => void) {
	rosterListeners.add(listener);
	return () => rosterListeners.delete(listener);
}

export function useWaitingDesks(): string[] {
	return useSyncExternalStore(subscribe, () => waiting, () => waiting);
}

export function useBackgroundUnread(): Record<string, number> {
	return usePeers(useSyncExternalStore((listener) => {
		listeners.add(listener);
		return () => listeners.delete(listener);
	}, () => counts));
}

export function useBackgroundRosters(): Record<string, RosterEntry[]> {
	return usePeers(useSyncExternalStore(subscribe, () => rosters));
}

export function useLocalRestartRoster(): RosterEntry[] | undefined {
	return useSyncExternalStore(subscribe, () => rosters[LOCAL_DESK]);
}

/** Release every watch when the main window leaves. */
export function stopWatches() {
	for (const one of watched.values()) one.stop();
	watched.clear();
	recount();
	republish();
}

/** Each desk's last roster, for the moment after switching back to it. */
const rosterCache = new Map<string, RosterEntry[]>();
const ROSTER_KEY = "hotline.desk.roster";

// A forgotten pairing must not hand the next connection a cached roster.
watchDesks(() => {
	for (const id of rosterCache.keys()) {
		if (allDesks().some((desk) => desk.id === id && desk.state !== "revoked")) continue;
		rosterCache.delete(id);
		try {
			localStorage.removeItem(`${ROSTER_KEY}:${id}`);
		} catch { /* Private mode. */ }
	}
});

/**
 * A remote desk's roster is also kept across restarts: a desk that can't be
 * reached at launch still shows its teammates as they last were, dimmed in
 * the rail, which is what the "Can't reach" band promises. The local desk is
 * always there.
 */
export function cachedRoster(deskId: string): RosterEntry[] | undefined {
	const held = rosterCache.get(deskId);
	if (held !== undefined || deskId === LOCAL_DESK) return held;
	try {
		const raw = localStorage.getItem(`${ROSTER_KEY}:${deskId}`);
		const kept = raw === null ? undefined : (JSON.parse(raw) as RosterEntry[]);
		if (Array.isArray(kept)) rosterCache.set(deskId, kept);
		return Array.isArray(kept) ? kept : undefined;
	} catch {
		return undefined;
	}
}

export function keepRoster(deskId: string, roster: RosterEntry[]) {
	rosterCache.set(deskId, roster);
	if (deskId === LOCAL_DESK) return;
	try {
		localStorage.setItem(`${ROSTER_KEY}:${deskId}`, JSON.stringify(roster));
	} catch {
		// Quota, private mode: the in-memory copy still serves this session.
	}
}
