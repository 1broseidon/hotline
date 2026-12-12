import { useEffect, useMemo, useSyncExternalStore } from "react";
import { chatWindow } from "./chatWindow";
import { activeDeskId, allDesks, type Desk, setActiveDesk, useActiveDesk, useDesks, watchDesks, wireFor } from "./desks";

export type Space = { id: string; name: string; deskIds: string[]; ungrouped?: boolean; unverified?: boolean; needsPairing?: boolean };
type Status = Pick<Space, "id" | "name">;

// The grouping is a view, never a grant. Only the desk's own authenticated
// response counts, not a link name, a neighbour's member list or storage.
// A warm, temporarily offline desk keeps its last answer on that bridge.
// A pre-0.53 owner can still open the desk but cannot read its Space.
// Keep that refusal distinct from a verified, ungrouped desk (null).
const NEEDS_PAIRING = Symbol("needs-pairing");
const status = new Map<string, Status | null | typeof NEEDS_PAIRING>();
const requests = new Map<string, symbol>();
const listeners = new Set<() => void>();
let registry: Desk[] | undefined;
let rows: Space[] = [];

function spaces(): Space[] {
	const desks = allDesks();
	if (desks === registry) return rows;
	registry = desks;
	const byId = new Map<string, Space>();
	for (const desk of desks) {
		const result = status.get(desk.id);
		const known = result === NEEDS_PAIRING ? undefined : result;
		const id = known?.id ?? `desk:${desk.id}`;
		const row = byId.get(id);
		if (row) row.deskIds.push(desk.id);
		else byId.set(id, {
			id, name: known?.name ?? desk.name, deskIds: [desk.id],
			...(!known ? { ungrouped: true } : {}),
			...(known === undefined ? { unverified: true } : {}),
			...(result === NEEDS_PAIRING ? { needsPairing: true } : {}),
		});
	}
	rows = [...byId.values()];
	return rows;
}

function subscribe(listener: () => void) {
	listeners.add(listener);
	const stop = watchDesks(listener);
	return () => {
		listeners.delete(listener);
		stop();
	};
}

export function useSpaces(): Space[] {
	return useSyncExternalStore(subscribe, spaces, spaces);
}

export function useActiveSpace(): Space | undefined {
	const desk = useActiveDesk();
	return useSpaces().find((space) => desk && space.deskIds.includes(desk.id));
}

/** Only the active Space feeds the team, its shortcuts, pickers and cards. */
export function useSpaceDesks(): Desk[] {
	const space = useActiveSpace();
	const desks = useDesks();
	return useMemo(() => desks.filter((desk) => space?.deskIds.includes(desk.id)), [desks, space]);
}

export function spaceDesks(): Desk[] {
	const here = activeDeskId();
	const space = spaces().find((one) => here !== null && one.deskIds.includes(here));
	return allDesks().filter((desk) => space?.deskIds.includes(desk.id));
}

// Invalidate synchronously on replacement, before a new endpoint can
// inherit its predecessor's membership or its outstanding status reply.
let previous = allDesks();
watchDesks(() => {
	const desks = allDesks();
	if (desks === previous) return;
	registry = undefined;
	for (const before of previous) {
		const now = desks.find((desk) => desk.id === before.id);
		if (!now || now.origin !== before.origin || now.token !== before.token || unavailable(now)) {
			status.delete(before.id);
			requests.delete(before.id);
		}
	}
	previous = desks;
});

function unavailable(desk: Desk) {
	return desk.state === "revoked" || desk.state === "outdated";
}

function validStatus(answer: Status | undefined): answer is Status {
	return !!answer && typeof answer.id === "string" && /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(answer.id)
		&& typeof answer.name === "string" && !!answer.name.trim() && [...answer.name].length <= 48 && !/[\p{Cc}\p{Cf}]/u.test(answer.name);
}

async function refresh(desk: Desk) {
	if (unavailable(desk) || desk.state === "unreachable") return;
	const request = Symbol();
	requests.set(desk.id, request);
	const answer = await wireFor(desk.id).command("spaces.status", {}).catch((error: unknown): typeof NEEDS_PAIRING | undefined =>
		desk.kind === "remote" && error instanceof Error && error.message === "Desk only, or pair again." ? NEEDS_PAIRING : undefined,
	);
	if (requests.get(desk.id) !== request) return;
	requests.delete(desk.id);
	const before = status.get(desk.id);
	const next = answer === NEEDS_PAIRING || answer === null || validStatus(answer) ? answer : undefined;
	if (before === next || (before && next && before !== NEEDS_PAIRING && next !== NEEDS_PAIRING && before.id === next.id && before.name === next.name)) return;
	if (next === undefined) status.delete(desk.id);
	else status.set(desk.id, next);
	registry = undefined;
	for (const listener of listeners) listener();
}

export function refreshSpaces(): void {
	for (const desk of allDesks()) void refresh(desk);
}

const LAST = "hotline.space.last:";
const last = new Map<string, string>();

/** Membership follows the active desk. A saved selection can never add a member. */
export function switchSpace(id: string) {
	const target = spaces().find((space) => space.id === id);
	if (!target || chatWindow !== null) return;
	let wanted = last.get(id);
	try {
		wanted ??= localStorage.getItem(LAST + id) ?? undefined;
	} catch { /* The in-memory selection still works. */ }
	const desk = wanted && target.deskIds.includes(wanted) ? wanted : target.deskIds[0];
	if (desk) setActiveDesk(desk);
}

/** One observer for the main window. A detached conversation stays on its desk. */
export function useSpaceWatch() {
	const desks = useDesks();
	const active = useActiveDesk();
	const space = useActiveSpace();
	useEffect(() => {
		if (chatWindow !== null || !space || !active) return;
		last.set(space.id, active.id);
		try {
			localStorage.setItem(LAST + space.id, active.id);
		} catch { /* Private mode. */ }
	}, [space, active]);
	useEffect(() => {
		if (chatWindow !== null) return;
		const stops = desks.map((desk) => {
			const line = wireFor(desk.id);
			line.connect();
			return line.onConnection((state) => {
				if (state === "open") void refresh(desk);
			});
		});
		const timer = setInterval(refreshSpaces, 30_000);
		window.addEventListener("focus", refreshSpaces);
		return () => {
			for (const stop of stops) stop();
			clearInterval(timer);
			window.removeEventListener("focus", refreshSpaces);
		};
	}, [desks]);
}
