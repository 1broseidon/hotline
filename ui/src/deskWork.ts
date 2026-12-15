import { useEffect, useState } from "react";
import { useFullSeats } from "./deskAsks";
import { wireFor } from "./desks";
import type { DeskAnswer, DeskAsk } from "./generated/contract";

/**
 * What a seat that may read and answer the cards of teammates asking to
 * work on a desk is granted in its hello (`wire/seat.rs`, `DESK_ASKS`): the
 * desk's own window, the owner's phone and a desktop paired as owner.
 */
const DESK_ASKS = "deskAsks";

/**
 * A teammate on another desk asking to work on the desk `on`: that desk's
 * own card, read over this window's seat on it and never from the asking
 * desk, so only the person's own seat can answer it.
 */
export type WorkAsk = { on: string; ask: DeskAsk; key: string; ts: number };

const NO_ASKS: WorkAsk[] = [];

/**
 * The cards waiting on each of `deskIds` this window may answer, oldest
 * first, kept as each desk sends them: a push, never a poll. A desk that
 * closes drops its cards, since a card does not outlive its connection.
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
		const publish = () => {
			const next = [...byDesk.values()].flat().sort((a, b) => a.ts - b.ts);
			setAsks(next.length === 0 ? NO_ASKS : next);
		};
		const stops = wanted.split("\n").flatMap((on) => {
			const wire = wireFor(on);
			const show = (items: DeskAsk[]) => {
				byDesk.set(on, items.map((ask) => ({ on, ask, key: `${on}\u0000desk-ask:${ask.id}`, ts: ask.at })));
				publish();
			};
			return [
				wire.onConnection((state) => {
					if (state !== "open") show([]);
				}),
				wire.subscribe<DeskAsk>({ view: "deskAsks" }, { snapshot: show, event: () => {}, refused: () => show([]) }),
			];
		});
		return () => {
			for (const stop of stops) stop();
		};
	}, [wanted]);
	return asks;
}

/** The person's answer to a card, sent to the desk the work would happen on. */
export function answerWork(on: string, ask: string, answer: DeskAnswer): Promise<null> {
	return wireFor(on).command("desks.answer", { ask, answer });
}
