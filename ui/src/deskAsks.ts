import { spaceDesks } from "./spaces";
import { useEffect, useState } from "react";
import { deskAskKey, settleAnswer } from "./answering";
import type { TranscriptEvent } from "./generated/contract";
import { wireFor } from "./desks";
import { dmOf, watchThread } from "./tape";
import type { RosterEntry } from "./wire";

/**
 * The asks between teammates waiting on the person, from every desk the
 * window shows (task-577): what the Needs you line by the message box
 * offers in every conversation, whichever teammate is open. Only a card one
 * teammate's ask of another raised moves here (`collab:`); every other card
 * stays in its own conversation.
 *
 * Nothing loads every tape: a desk's roster already says which teammates
 * have a card waiting (`RosterEntry.waiting`, the rail's amber), and only
 * those conversations are read, through the stores their panes share.
 */

export type PermissionCard = Extract<TranscriptEvent, { kind: "permission" }>;

/** One waiting ask: the desk and the conversation whose card it is, and the card. */
export type DeskAsk = { deskId: string; personaId: string; event: PermissionCard; key: string };

/** A conversation to look in: a teammate on a desk. */
export type AskSource = { deskId: string; personaId: string };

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
 * on such a desk it offers only the asks in conversations the window has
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

/** The teammates whose conversation has a card waiting, on each desk. */
export function waitingSources(rosters: Readonly<Record<string, readonly RosterEntry[]>>): AskSource[] {
	return Object.entries(rosters).flatMap(([deskId, roster]) =>
		roster.filter((entry) => entry.waiting).map((entry) => ({ deskId, personaId: entry.persona.id })),
	);
}

/**
 * The asks still waiting in these conversations, oldest first. A card is
 * one desk's: the same id on two desks is two cards.
 */
export function teammateAsks(read: readonly (AskSource & { events: readonly TranscriptEvent[] })[]): DeskAsk[] {
	const found = new Map<string, DeskAsk>();
	for (const { deskId, personaId, events } of read) {
		for (const event of events) {
			if (!isTeammateAsk(event) || event.decision !== undefined) continue;
			const key = `${deskId}\u0000${event.id}`;
			found.set(key, { deskId, personaId, event, key });
		}
	}
	return [...found.values()].sort((a, b) => a.event.ts - b.event.ts || (a.key < b.key ? -1 : 1));
}

const NONE: DeskAsk[] = [];

function same(a: readonly DeskAsk[], b: readonly DeskAsk[]): boolean {
	return a.length === b.length && a.every((one, at) => one.key === b[at]?.key && one.event === b[at]?.event);
}

/**
 * The waiting asks in `sources`' conversations, kept as their tapes move. A
 * card the tape shows decided frees whatever answer was out for it, whether
 * or not it is drawn anywhere, so a card raised again with the same id is
 * never stuck answering.
 */
export function useDeskAsks(sources: readonly AskSource[]): DeskAsk[] {
	const wanted = [...new Set(sources.map((one) => `${one.deskId}\u0000${one.personaId}`))].sort().join("\n");
	const [asks, setAsks] = useState<DeskAsk[]>(NONE);
	useEffect(() => {
		if (wanted === "") {
			setAsks(NONE);
			return;
		}
		const watched: (AskSource & { events(): readonly TranscriptEvent[]; stop(): void })[] = [];
		const read = () => {
			const tapes = watched.map((one) => ({ deskId: one.deskId, personaId: one.personaId, events: one.events() }));
			for (const { deskId, events } of tapes) {
				for (const event of events) if (isTeammateAsk(event) && event.decision !== undefined) settleAnswer(deskAskKey(deskId, event));
			}
			const next = teammateAsks(tapes);
			setAsks((known) => (same(known, next) ? known : next));
		};
		for (const line of wanted.split("\n")) {
			const [deskId = "", personaId = ""] = line.split("\u0000");
			watched.push({ deskId, personaId, ...watchThread(deskId, dmOf(personaId), read) });
		}
		read();
		return () => {
			for (const one of watched) one.stop();
		};
	}, [wanted]);
	return asks.every((ask) => sources.some((source) => source.deskId === ask.deskId && source.personaId === ask.personaId)) ? asks : NONE;
}
