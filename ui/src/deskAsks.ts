import { spaceDesks } from "./spaces";
import { useEffect, useRef, useState } from "react";
import { askKey, deskAskKey, settleAnswer } from "./answering";
import { type Ask, waits } from "./components/transcript/AskCard";
import type { ThreadId, ThreadSummary, TranscriptEvent } from "./generated/contract";
import { activeDeskId, wireFor } from "./desks";
import { dmOf, watchThread } from "./tape";
import type { RosterEntry } from "./wire";

/**
 * Every card waiting on the person, from every desk the window shows: what
 * the Needs you line by the message box offers in every conversation,
 * whichever teammate is open, so nobody goes from computer to computer to
 * answer them.
 *
 * Nothing loads every tape: a desk's roster already says which teammates
 * have a card waiting (`RosterEntry.waiting`, the rail's amber), and only
 * those are read, through the stores their panes share: the conversation,
 * and the threads the desk lists as waiting.
 */

export type PermissionCard = Extract<TranscriptEvent, { kind: "permission" }>;

/** One waiting card: the desk, the teammate and the thread it is in, and the card. */
export type DeskAsk = { deskId: string; personaId: string; thread: ThreadId; event: Ask; key: string };

/** Whose cards to look for: a teammate on a desk, and what its roster row said last, so its threads are listed again when that moves. */
export type AskSource = { deskId: string; personaId: string; row?: RosterEntry };

/** What a thread holds now. */
type Read = { deskId: string; personaId: string; thread: ThreadId; events: readonly TranscriptEvent[] };

/** Whether a card is one teammate's ask of another. */
export function isTeammateAsk(event: TranscriptEvent): event is PermissionCard {
	return event.kind === "permission" && event.requestId.startsWith("collab:");
}

/**
 * What only a desk or owner seat is granted in its hello (`wire/seat.rs`,
 * `Seat::capabilities`): a companion's seat lacks it.
 */
const FULL_SEAT = "agentSwitch";

/**
 * The desks in `deskIds` this window holds a desk or owner seat on, kept as
 * each connection opens. A companion's seat is held to eight subscriptions
 * (`wire/subscribe.rs`) and a ninth is refused, maybe the open
 * conversation's own tape, so the line reads no other conversation there:
 * on such a desk it offers only the cards in conversations the window has
 * open anyway, and the rail's amber still says who else waits. A desk that
 * has not answered the hello yet counts as a companion's until it does.
 * `capability` asks the same of another word a hello grants.
 */
export function useFullSeats(deskIds: readonly string[], capability: string = FULL_SEAT): ReadonlySet<string> {
	const wanted = [...new Set(deskIds)].sort().join("\n");
	const [full, setFull] = useState<ReadonlySet<string>>(NO_DESKS);
	useEffect(() => {
		const ids = wanted === "" ? [] : wanted.split("\n").filter((id) => spaceDesks().some((desk) => desk.id === id));
		const read = () => {
			const next = ids.filter((id) => wireFor(id).can(capability));
			setFull((known) => (known.size === next.length && next.every((id) => known.has(id)) ? known : new Set(next)));
		};
		const stops = ids.map((id) => wireFor(id).onConnection(read));
		read();
		return () => {
			for (const stop of stops) stop();
		};
	}, [wanted, capability]);
	return full;
}

const NO_DESKS: ReadonlySet<string> = new Set();

/** The teammates with a card waiting, on each desk. */
export function waitingSources(rosters: Readonly<Record<string, readonly RosterEntry[]>>): AskSource[] {
	return Object.entries(rosters).flatMap(([deskId, roster]) =>
		roster.filter((entry) => entry.waiting).map((entry) => ({ deskId, personaId: entry.persona.id, row: entry })),
	);
}

/**
 * The cards still waiting in these threads, oldest first. A card is one
 * desk's: the same id on two desks is two cards.
 */
export function waitingCards(read: readonly Read[], now: number = Date.now()): DeskAsk[] {
	const found = new Map<string, DeskAsk>();
	for (const { deskId, personaId, thread, events } of read) {
		for (const event of events) {
			if (!waits(event, now)) continue;
			// A teammate's ask of another is on both their tapes when both are on this desk: one card.
			const key = isTeammateAsk(event) ? `${deskId}\u0000${event.id}` : `${deskId}\u0000${thread.kind}:${thread.key}\u0000${event.id}`;
			found.set(key, { deskId, personaId, thread, event, key });
		}
	}
	return [...found.values()].sort((a, b) => a.event.ts - b.event.ts || (a.key < b.key ? -1 : 1));
}

const NONE: DeskAsk[] = [];

function same(a: readonly DeskAsk[], b: readonly DeskAsk[]): boolean {
	return a.length === b.length && a.every((one, at) => one.key === b[at]?.key && one.event === b[at]?.event);
}

/** What in a teammate's row says its threads may have moved: a turn in one starting or ending, or a card landing. */
function threadsSign(row: RosterEntry | undefined): string {
	if (row === undefined) return "";
	return [row.session.state, ...(row.sides ?? []).map((side) => `${side.sideId}:${side.working}`), ...(row.workingJobs ?? []), ...(row.workingCalls ?? [])].join(",");
}

/**
 * The cards waiting on `sources`' teammates, kept as their tapes move. A
 * teammate the roster says is waiting has its threads listed too, since the
 * card may be in one of them; they are listed again when its row moves and
 * when a card in one of them is settled, as the next may be in another. A
 * card a tape shows settled frees whatever answer was out for it, whether
 * or not it is drawn anywhere, so a card raised again with the same id is
 * never stuck answering.
 */
export function useDeskAsks(sources: readonly AskSource[]): DeskAsk[] {
	const wanted = [...new Set(sources.map((one) => [one.deskId, one.personaId, one.row === undefined ? "" : "waiting"].join("\u0000")))].sort().join("\n");
	const signs = sources.map((one) => `${one.deskId}/${one.personaId}:${threadsSign(one.row)}`).sort().join("\n");
	const [asks, setAsks] = useState<DeskAsk[]>(NONE);
	const relist = useRef<() => void>(() => {});
	useEffect(() => {
		if (wanted === "") {
			setAsks(NONE);
			return;
		}
		const watched = new Map<string, Omit<Read, "events"> & { events(): readonly TranscriptEvent[]; stop(): void }>();
		let ended = false;
		let known: DeskAsk[] = NONE;
		const read = () => {
			if (ended) return;
			const tapes = [...watched.values()].map((one) => ({ deskId: one.deskId, personaId: one.personaId, thread: one.thread, events: one.events() }));
			const now = Date.now();
			for (const { deskId, events } of tapes) {
				for (const event of events) {
					if (!isCard(event) || waits(event, now)) continue;
					settleAnswer(deskAskKey(deskId, event));
					if (deskId === activeDeskId()) settleAnswer(askKey(event));
				}
			}
			const next = waitingCards(tapes, now);
			if (same(known, next)) return;
			const settled = known.some((one) => one.thread.kind !== "dm" && !next.some((other) => other.key === one.key));
			known = next;
			setAsks(next);
			if (settled) list();
		};
		const watch = (deskId: string, personaId: string, thread: ThreadId) => {
			const key = `${deskId}\u0000${thread.kind}\u0000${thread.key}`;
			if (watched.has(key)) return;
			watched.set(key, { deskId, personaId, thread, ...watchThread(deskId, thread, read) });
		};
		const list = () => {
			for (const line of wanted.split("\n")) {
				const [deskId = "", personaId = "", waiting = ""] = line.split("\u0000");
				if (waiting === "") continue;
				void wireFor(deskId)
					.command("thread.list", { personaId })
					.then(
						(rows: ThreadSummary[] | null) => {
							if (ended) return;
							for (const row of rows ?? []) if (row.waiting && row.thread.kind !== "dm") watch(deskId, personaId, row.thread);
							read();
						},
						() => {},
					);
			}
		};
		relist.current = list;
		for (const line of wanted.split("\n")) {
			const [deskId = "", personaId = ""] = line.split("\u0000");
			watch(deskId, personaId, dmOf(personaId));
		}
		read();
		return () => {
			ended = true;
			relist.current = () => {};
			for (const one of watched.values()) one.stop();
		};
	}, [wanted]);
	// biome-ignore lint/correctness/useExhaustiveDependencies: a teammate's row moving is what lists its threads again.
	useEffect(() => relist.current(), [wanted, signs]);
	return asks.every((ask) => sources.some((source) => source.deskId === ask.deskId && source.personaId === ask.personaId)) ? asks : NONE;
}

/** The kinds of event a person answers. */
const CARDS: ReadonlySet<string> = new Set<Ask["kind"]>(["permission", "human_action", "credential_ask", "passkey_ask", "secret_use_ask", "cookie_ask", "exchange_paused", "quiet_paused"]);

export function isCard(event: TranscriptEvent): event is Ask {
	return CARDS.has(event.kind);
}
