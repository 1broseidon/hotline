import { useEffect, useState } from "react";
import { useFullSeats } from "./deskAsks";
import { wireFor } from "./desks";
import type { DeskAnswer, DeskAnswered, DeskAsk } from "./generated/contract";

/**
 * What a seat that may read and answer the cards of teammates asking to
 * work on a desk is granted in its hello (`wire/seat.rs`, `DESK_ASKS`): the
 * desk's own window, the person's phone and any desktop of the Space.
 */
const DESK_ASKS = "deskAsks";

/** What a seat that may also read who answered a card is granted (`DESK_WORK`). */
const DESK_WORK = "deskWork";

/** How long a card answered somewhere else stays, saying who answered it. */
export const ANSWERED_MS = 6_000;

/**
 * A teammate on another desk asking to work on the desk `on`: that desk's
 * own card, read over this window's seat on it and never from the asking
 * desk, so only the person's own seat can answer it. `answered` is set
 * once another window or phone answered it first: the card then says who,
 * for a moment, with no keys.
 */
export type WorkAsk = { on: string; ask: DeskAsk; key: string; ts: number; answered?: DeskAnswered };

const NO_ASKS: WorkAsk[] = [];

/** Only answers the target acknowledged from this window, by `on` and card id: their leaving needs no word. */
const sentHere = new Set<string>();

const cardOf = (on: string, id: string) => `${on}\u0000${id}`;

/**
 * The cards waiting on each of `deskIds` this window may answer, oldest
 * first, kept as each desk sends them: a push, never a poll. A desk that
 * closes drops its cards, since a card does not outlive its connection.
 * A card answered first by another window or phone stays a moment with
 * that answer, where the desk says who gave it.
 */
export function useWorkAsks(deskIds: readonly string[]): WorkAsk[] {
	const seats = useFullSeats(deskIds, DESK_ASKS);
	const wanted = [...seats].sort().join("\n");
	const [asks, setAsks] = useState<WorkAsk[]>(NO_ASKS);
	useEffect(() => {
		if (wanted === "") {
			setAsks(NO_ASKS);
			return;
		}
		const byDesk = new Map<string, WorkAsk[]>();
		const answers = new Map<string, DeskAnswered[]>();
		/** Cards answered elsewhere, kept until their moment is over. */
		const gone = new Map<string, { card: WorkAsk; timer: ReturnType<typeof setTimeout> }>();
		const publish = () => {
			const next = [...byDesk.values(), [...gone.values()].map((one) => one.card)].flat().sort((a, b) => a.ts - b.ts);
			setAsks(next.length === 0 ? NO_ASKS : next);
		};
		/** Cards that left before their answer was heard: the answer may follow. */
		const left = new Map<string, WorkAsk>();
		const keepAnswered = (card: WorkAsk, answered: DeskAnswered) => {
			forget(card.key);
			gone.set(card.key, { card: { ...card, answered }, timer: setTimeout(() => { gone.delete(card.key); publish(); }, ANSWERED_MS) });
		};
		const forget = (key: string) => {
			const one = gone.get(key);
			if (one === undefined) return;
			clearTimeout(one.timer);
			gone.delete(key);
		};
		const stops = wanted.split("\n").flatMap((on) => {
			const wire = wireFor(on);
			const show = (items: DeskAsk[]) => {
				const before = byDesk.get(on) ?? [];
				const now = items.map((ask): WorkAsk => ({ on, ask, key: `${on}\u0000desk-ask:${ask.id}`, ts: ask.at }));
				for (const card of before) {
					if (now.some((one) => one.key === card.key)) continue;
					if (sentHere.delete(cardOf(on, card.ask.id))) continue;
					const answered = answers.get(on)?.find((one) => one.id === card.ask.id);
					if (answered === undefined) {
						left.set(card.key, card);
						// A card that ran out or was taken back has no answer to wait for: keep only the last few.
						for (const key of left.keys()) if (left.size > 16) left.delete(key);
					}
					else keepAnswered(card, answered);
				}
				for (const card of now) {
					forget(card.key);
					left.delete(card.key);
				}
				byDesk.set(on, now);
				publish();
			};
			const heard = (items: DeskAnswered[]) => {
				answers.set(on, items);
				// The answer can land after its card has left: the card says so then.
				for (const [key, card] of left) {
					const answered = card.on === on ? items.find((one) => one.id === card.ask.id) : undefined;
					if (answered === undefined) continue;
					left.delete(key);
					keepAnswered(card, answered);
				}
				publish();
			};
			return [
				wire.onConnection((state) => {
					if (state !== "open") {
						answers.delete(on);
						for (const [key, one] of gone) if (one.card.on === on) forget(key);
						byDesk.set(on, []);
						for (const [key, card] of left) if (card.on === on) left.delete(key);
						publish();
					}
				}),
				// Who answered is read first, so a card leaving finds its answer.
				...(wire.can(DESK_WORK) ? [wire.subscribe<DeskAnswered>({ view: "deskAnswers" }, { snapshot: heard, event: () => {}, refused: () => heard([]) })] : []),
				wire.subscribe<DeskAsk>({ view: "deskAsks" }, { snapshot: show, event: () => {}, refused: () => show([]) }),
			];
		});
		return () => {
			for (const stop of stops) stop();
			for (const key of [...gone.keys()]) forget(key);
		};
	}, [wanted]);
	return asks;
}

/** The person's answer to a card, sent to the desk the work would happen on. The first answer from any window or phone wins. */
export function answerWork(on: string, ask: string, answer: DeskAnswer): Promise<null> {
	const card = cardOf(on, ask);
	return wireFor(on).command("desks.answer", { ask, answer }).then((value) => {
		// A card may leave before a losing reply. Until the target confirms
		// our answer, retain it for the authoritative winner snapshot.
		sentHere.add(card);
		for (const key of sentHere) if (sentHere.size > 32) sentHere.delete(key);
		return value;
	});
}

/** How long a card's Allow for lets its teammate work, shortest first; the key itself is `ALLOW_FOR`. */
export const ALLOW_CHOICES: readonly { answer: DeskAnswer; name: string }[] = [
	{ answer: "once", name: "Once" },
	{ answer: "minutes15", name: "15 minutes" },
	{ answer: "hour1", name: "1 hour" },
	{ answer: "hours8", name: "8 hours" },
	{ answer: "day1", name: "1 day" },
];

/** What a press on Allow for itself answers, without opening its menu. */
export const ALLOW_FOR: DeskAnswer = "minutes15";

/** An answer as a card that was answered elsewhere says it. */
export function answeredWords(answered: DeskAnswered): string {
	const words: Record<DeskAnswer, string> = {
		deny: "Deny",
		once: "Allow once",
		minutes15: "Allow for 15 minutes",
		hour1: "Allow for 1 hour",
		hours8: "Allow for 8 hours",
		day1: "Allow for 1 day",
		always: "Always allow",
	};
	return `${answered.by} answered: ${words[answered.answer]}.`;
}
