import { useEffect, useMemo, useSyncExternalStore } from "react";
import { chatWindow } from "./chatWindow";
import { activeDeskId, allDesks, type Desk, LOCAL_DESK, setActiveDesk, useActiveDesk, useDesks, watchDesks, wireFor } from "./desks";
import type { SpaceComing, SpaceMemberKind, SpaceMembersAnswer } from "./generated/contract";

export type Space = { id: string; name: string; deskIds: string[]; ungrouped?: boolean; unverified?: boolean; needsPairing?: boolean };
type Status = Pick<Space, "id" | "name">;

// The grouping is a view, never a grant. This computer's desk's own member
// list (below) says who is in its Space; for every other desk only that
// desk's own authenticated response counts, not a link name, a neighbour's
// member list or storage.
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
	const listed = list?.desks ?? [];
	for (const desk of desks) {
		const member = listed.some((one) => memberSeat(listed, one, desks) === desk.id) ? list?.space : undefined;
		const result = member ?? status.get(desk.id);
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

/* The computers this desk is bringing into its Space (coming.ts). Before
 * Spaces the window listed every computer's teammates together, so one that
 * has yet to update keeps its place with the Space it is joining. Only what
 * is shown follows this: `useSpaces` still says it is not in. */
let joining: readonly SpaceComing[] = [];
let shownFrom: Space[] | undefined;
let shown: Space[] = [];

/** Says who is on the way in. One that was refused or is in another Space is not. */
export function showJoining(coming: readonly SpaceComing[]): void {
	const next = coming.filter((one) => one.state !== "refused" && one.state !== "elsewhere");
	const ids = (all: readonly SpaceComing[]) => JSON.stringify(all.map((one) => [one.deskId, one.key]));
	if (ids(next) === ids(joining)) return;
	joining = next;
	shownFrom = undefined;
	for (const listener of listeners) listener();
}

function shownSpaces(): Space[] {
	const all = spaces();
	if (all === shownFrom) return shown;
	shownFrom = all;
	const home = all.find((space) => space.deskIds.includes(LOCAL_DESK));
	const arriving = allDesks().filter((desk) => desk.kind === "remote" && !home?.deskIds.includes(desk.id)
		&& joining.some((one) => one.deskId === desk.id && one.key === desk.key)).map((desk) => desk.id);
	shown = !home || home.ungrouped || arriving.length === 0 ? all : all.flatMap((space) => {
		if (space === home) return [{ ...space, deskIds: [...space.deskIds, ...arriving] }];
		const deskIds = space.deskIds.filter((id) => !arriving.includes(id));
		return deskIds.length === 0 ? [] : [{ ...space, deskIds }];
	});
	return shown;
}

/** The Spaces as the window lists them, each with the computers on their way into it. */
export function useShownSpaces(): Space[] {
	return useSyncExternalStore(subscribe, shownSpaces, shownSpaces);
}

export function useActiveSpace(): Space | undefined {
	const desk = useActiveDesk();
	return useShownSpaces().find((space) => desk && space.deskIds.includes(desk.id));
}

/** Only the active Space feeds the team, its shortcuts, pickers and cards. */
export function useSpaceDesks(): Desk[] {
	const space = useActiveSpace();
	const desks = useDesks();
	return useMemo(() => desks.filter((desk) => space?.deskIds.includes(desk.id)), [desks, space]);
}

export function spaceDesks(): Desk[] {
	const here = activeDeskId();
	const space = shownSpaces().find((one) => here !== null && one.deskIds.includes(here));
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
		if (!now || now.key !== before.key || now.origin !== before.origin || now.token !== before.token || unavailable(now)) {
			status.delete(before.id);
			requests.delete(before.id);
			if (before.id === LOCAL_DESK) {
				showJoining([]);
				publishList(null);
				rebindListWatch();
			}
		}
	}
	previous = desks;
	if (listListeners.size + pushListeners.size > 0 && watchedLocal === null && desks.some((desk) => desk.id === LOCAL_DESK)) {
		rebindListWatch();
	}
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
	if (desk.id === LOCAL_DESK && stopListSub === null) void readMembers();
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
	const target = shownSpaces().find((space) => space.id === id);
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

/*
 * The Space's member list (0.53.0-beta.4), as this computer's desk keeps it:
 * the desks and phones in the Space, what changed and who signed it, and the
 * one switch for messages between its desks. The window draws Settings ›
 * Devices from it, and groups the desks it shows by it, only where this
 * computer's desk is a desktop in the Space: a server admits and removes
 * nobody, and a Space of servers alone keeps its desk-by-desk pairing. No
 * list (an ungrouped desk, a desk from before the list, a refusal) is null,
 * and everything reads as it did before the list.
 */
export type SpaceList = SpaceMembersAnswer;
type ListedDesk = SpaceList["desks"][number];

const SPACE_MEMBERS_PUSH = "spaceMembersPush";

let list: SpaceList | null = null;
let listRequest: symbol | null = null;
let listTimer: ReturnType<typeof setInterval> | null = null;
let stopListConn: (() => void) | null = null;
let stopListSub: (() => void) | null = null;
let watchedLocal: ReturnType<typeof wireFor> | null = null;
let pushActive = false;
const listListeners = new Set<() => void>();
const pushListeners = new Set<() => void>();
const LIST_EVERY_MS = 4000;

/** Whether the local desk advertises `spaceMembersPush` on its current session. */
export function hasSpaceMembersPush(): boolean {
	return allDesks().some((desk) => desk.id === LOCAL_DESK) && wireFor(LOCAL_DESK).can(SPACE_MEMBERS_PUSH);
}

function stopListFallback() {
	if (listTimer !== null) {
		clearInterval(listTimer);
		listTimer = null;
	}
}

function stopListSubscription() {
	stopListSub?.();
	stopListSub = null;
}

function startListFallback() {
	if (listTimer === null) {
		void readMembers();
		listTimer = setInterval(() => {
			void readMembers();
			for (const listener of pushListeners) listener();
		}, LIST_EVERY_MS);
	}
}

function tearDownListWatch() {
	stopListConn?.();
	stopListConn = null;
	stopListSubscription();
	stopListFallback();
	watchedLocal = null;
	pushActive = false;
}

function rebindListWatch() {
	tearDownListWatch();
	if (listListeners.size + pushListeners.size === 0) return;
	if (!allDesks().some((desk) => desk.id === LOCAL_DESK)) return;
	const wire = wireFor(LOCAL_DESK);
	watchedLocal = wire;
	stopListConn = wire.onConnection((state) => {
		if (watchedLocal !== wire) return;
		if (state === "open") {
			if (wire.can(SPACE_MEMBERS_PUSH)) {
				pushActive = true;
				stopListFallback();
				stopListSubscription();
				// The core delivers one whole `SpaceMembersAnswer | null` object as `snapshot`.
				stopListSub = wire.subscribe<SpaceList | null>({ view: "spaceMembers" }, {
					snapshot: (answer) => {
						applyList(answer);
						for (const listener of pushListeners) listener();
					},
					event: () => {},
					refused: () => {
						if (watchedLocal !== wire) return;
						pushActive = false;
						stopListSubscription();
						startListFallback();
					},
				});
			} else {
				pushActive = false;
				stopListSubscription();
				startListFallback();
			}
		} else {
			stopListSubscription();
			// Keep polling stopped once this wire advertised push; reconnect re-subscribes.
			if (!pushActive) startListFallback();
		}
	});
}

/**
 * The id this window knows a listed desk by: its own desk is the local one.
 * That id is this computer's alone: another member that names itself so has
 * no seat in this window (null), so nothing of it can reach this computer's
 * desk. Its row stays, and it is removed by its key.
 */
function windowDeskId(desk: Pick<ListedDesk, "deskId" | "self">): string | null {
	if (desk.self) return LOCAL_DESK;
	return desk.deskId === LOCAL_DESK ? null : desk.deskId;
}

type Listed = readonly Pick<ListedDesk, "deskId" | "key">[];
type Member = Pick<ListedDesk, "deskId" | "key" | "self">;
type Seats = readonly Pick<Desk, "id" | "kind" | "key">[];

/**
 * The id a listed member goes by in this window when that id is its own, or
 * null: its own desk is the local one; another member's id is its own only
 * while no other member shares it, it is not "local", and no desk of the
 * window holds it under another key. A link of that id is named by it.
 */
function memberId(listed: Listed, desk: Member, desks: Seats): string | null {
	const id = windowDeskId(desk);
	if (id === null || desk.self) return id;
	if (listed.some((other) => other.deskId === desk.deskId && other.key !== desk.key)) return null;
	return desks.some((row) => row.id === id && row.kind === "remote" && row.key !== desk.key) ? null : id;
}

/**
 * The window desk a listed member is reached through, or null: the one place
 * every screen asks, for grouping, controls, work, tags and moves. Its own desk
 * is the local one; another member is reached only through the window desk of
 * its own id (memberId) opened under its own key. A desk paired here under the
 * same id with another key is a different computer, open on its own row and
 * never this member's seat.
 */
export function memberSeat(listed: Listed, desk: Member, desks: Seats): string | null {
	const id = memberId(listed, desk, desks);
	if (id === null || desk.self) return id;
	return desks.some((row) => row.id === id && row.kind === "remote" && row.key === desk.key) ? id : null;
}

/** What kind of computer a member is, as the record that admitted it says. */
export function memberKind(from: SpaceList, desk: ListedDesk): SpaceMemberKind | undefined {
	return desk.kind ?? from.records.findLast((record) => record.type === "desk" && record.subject.id === desk.deskId && record.subject.key === desk.key)?.subject.kind;
}

function validList(answer: unknown): answer is SpaceList {
	if (typeof answer !== "object" || answer === null) return false;
	const { space, desks, devices, log, records, comms } = answer as Partial<SpaceList>;
	if (!validStatus(space) || typeof comms !== "boolean") return false;
	if (![desks, devices, log, records].every(Array.isArray)) return false;
	const named = (one: { name?: unknown }) => typeof one?.name === "string";
	return desks!.filter((desk) => desk?.self === true).length === 1
		&& desks!.every((desk) => named(desk) && typeof desk.deskId === "string" && typeof desk.key === "string")
		&& devices!.every((device) => named(device) && typeof device.id === "string" && typeof device.key === "string" && device.key.length > 0)
		&& log!.every((entry) => typeof entry?.signer === "string" && typeof entry.subject?.id === "string")
		&& records!.every((record) => typeof record?.subject?.id === "string");
}

function publishList(next: SpaceList | null) {
	if (JSON.stringify(next) === JSON.stringify(list)) return;
	list = next;
	registry = undefined;
	for (const listener of [...listListeners, ...listeners]) listener();
}

function applyList(answer: unknown) {
	const here = validList(answer) ? answer.desks.find((desk) => desk.self) : undefined;
	publishList(validList(answer) && here && memberKind(answer, here) === "desktop" ? answer : null);
}

/** Asks this computer's desk again. A refusal leaves what it last said; no list is null. */
async function readMembers(): Promise<void> {
	if (!allDesks().some((desk) => desk.id === LOCAL_DESK)) {
		publishList(null);
		return;
	}
	const request = Symbol();
	listRequest = request;
	let answer: unknown;
	try {
		answer = await wireFor(LOCAL_DESK).command("spaces.members", {});
	} catch {
		// Reconnecting, or a desk from before the list: nothing new to say.
		return;
	}
	if (listRequest !== request) return;
	applyList(answer);
}

function watchList(listener: () => void) {
	listListeners.add(listener);
	if (stopListConn === null) rebindListWatch();
	return () => {
		listListeners.delete(listener);
		if (listListeners.size + pushListeners.size === 0) tearDownListWatch();
	};
}

/**
 * Runs `listener` whenever the local desk pushes a `spaceMembers` snapshot,
 * on the single shared subscription. A desk that had no member list when this
 * window opened does not offer that one, as one just updated from 0.52 does
 * not: there it runs each time the list is asked for instead.
 */
export function onSpaceMembersPush(listener: () => void): () => void {
	pushListeners.add(listener);
	if (stopListConn === null) rebindListWatch();
	return () => {
		pushListeners.delete(listener);
		if (listListeners.size + pushListeners.size === 0) tearDownListWatch();
	};
}

/** The member list, pushed over `spaceMembers` when supported or polled otherwise. */
export function useSpaceMembers(): SpaceList | null {
	return useSyncExternalStore(watchList, () => list, () => list);
}

/** A desk or a phone a removal or a conversion names. */
type SpaceMemberNamed = { id: string; name: string; kind?: SpaceMemberKind };

/**
 * The member commands, sent to this computer's desk. Three are ahead of the
 * generated contract (`spaces.remove`'s `compromised` and `dryRun`, and
 * `spaces.convert`), so every one of them goes through here and nowhere else.
 */
async function askSpace(cmd: "spaces.remove" | "spaces.set_comms", params: Record<string, unknown>): Promise<unknown> {
	if (!allDesks().some((desk) => desk.id === LOCAL_DESK)) throw new Error("Open this computer's desk");
	const wire = wireFor(LOCAL_DESK);
	const answer = await (wire.command as (cmd: string, params: unknown) => Promise<unknown>).call(wire, cmd, params);
	if (params["dryRun"] !== true) await readMembers();
	return answer;
}

function namedOnes(answer: unknown, field: "falls" | "keeps" | "desks"): SpaceMemberNamed[] {
	const rows: unknown = typeof answer === "object" && answer !== null ? (answer as Record<string, unknown>)[field] : undefined;
	if (!Array.isArray(rows)) throw new Error("The desk did not say what this would change.");
	return rows.flatMap((row: { id?: unknown; deskId?: unknown; name?: unknown; kind?: SpaceMemberKind }) => {
		const id = row?.id ?? row?.deskId;
		return typeof id === "string" && typeof row.name === "string" ? [{ id, name: row.name, ...(row.kind ? { kind: row.kind } : {}) }] : [];
	});
}

/**
 * Removes a desk or a phone from the whole Space. `compromised` also removes
 * every desk and phone it added, and whatever those added.
 */
export async function removeFromSpace(id: string, key: string, compromised = false): Promise<void> {
	await askSpace("spaces.remove", compromised ? { id, key, compromised: true } : { id, key });
}

/** Who leaves with a member removed, and who of those it added stays. */
export type SpaceRemovalRead = { falls: SpaceMemberNamed[]; keeps: SpaceMemberNamed[] };

/** What removing `id` would take with it, plainly or as lost or compromised, and what it added that stays. Changes nothing. */
export async function removedWith(id: string, key: string, compromised: boolean): Promise<SpaceRemovalRead> {
	const answer = await askSpace("spaces.remove", { id, key, ...(compromised ? { compromised: true } : {}), dryRun: true });
	return { falls: namedOnes(answer, "falls"), keeps: namedOnes(answer, "keeps") };
}

/** The one switch for messages between the Space's desks. */
export async function setSpaceComms(on: boolean): Promise<void> {
	await askSpace("spaces.set_comms", { on });
}
