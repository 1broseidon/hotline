import { type MouseEvent, type ReactNode, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Person } from "../avatars";
import { type DeskAsk, isTeammateAsk, useDeskAsks, waitingSources } from "../deskAsks";
import type { TranscriptEvent } from "../generated/contract";
import { dmOf } from "../tape";
import type { RosterEntry } from "../wire";
import { type Ask, AskCard, askLine, nextLapse, openAsks } from "./transcript/AskCard";
import { TeammateAskCard } from "./transcript/Asks";
import { InboxRows, type InboxRowsContext } from "./transcript/InboxLines";

/**
 * One thing waiting on the person in the Needs you line: a card of the
 * open conversation, or a teammate's ask from any conversation on any desk
 * the window shows.
 */
type Waiting = { key: string; ts: number } & ({ kind: "card"; ask: Ask } | { kind: "teammate"; ask: DeskAsk });

/** How long the keys stay dead under a card that slid into an answered one's place. */
export const SLIDE_MS = 600;

/** A press that lands while the keys are held: it reaches no key. */
function swallow(event: MouseEvent) {
	event.preventDefault();
	event.stopPropagation();
}

/** What the composer takes from Needs you: the strip's words and toggle, and the card opened above it. */
export type NeedsYouLine = {
	work: { activity: { phase: "blocked"; word: string }; sleeping: false; open: boolean; onToggle(): void } | undefined;
	above: ReactNode | null;
	/** Opens the waiting ask for this teammate, by id or name, else the first teammate's ask: the inbox pane's Go to the card. */
	openAskTo(to: { id: string; name: string }): void;
};

/**
 * The Needs you line by the message box (task-577): the open
 * conversation's own cards, and every ask between teammates waiting on any
 * desk in the window (`rosters`, each desk's teammates), oldest first, so
 * an ask is answered from whichever conversation is open. One shows at a
 * time with "1 of 2" and Next. Which is open is the card, never its place:
 * when it settles the line falls to the first still waiting, and the keys
 * under a card that slid in stay dead a moment, so a second press of an
 * answered card's key never answers the next.
 */
export function useNeedsYou({
	personaId,
	ownerName,
	ownerHash,
	events,
	rosters,
	people,
	askRows,
	onOpenScreen,
}: {
	personaId: string;
	ownerName: string;
	ownerHash?: string | undefined;
	events: readonly TranscriptEvent[];
	rosters: Readonly<Record<string, readonly RosterEntry[]>>;
	people?: ReadonlyMap<string, Person> | undefined;
	askRows: InboxRowsContext;
	onOpenScreen?: (() => void) | undefined;
}): NeedsYouLine {
	/* A card with a time limit stops waiting when it runs out, tape or no tape. */
	const [clock, setClock] = useState(() => Date.now());
	const lapseAt = nextLapse(events, clock);
	useEffect(() => {
		if (lapseAt === undefined) return;
		const timer = setTimeout(() => setClock(Date.now()), Math.min(Math.max(lapseAt - Date.now(), 0) + 5, 2 ** 31 - 1));
		return () => clearTimeout(timer);
	}, [lapseAt]);
	const own = useMemo(() => openAsks(events, clock).filter((ask) => !isTeammateAsk(ask)), [events, clock]);
	const sources = useMemo(() => waitingSources(rosters), [rosters]);
	const teammates = useDeskAsks(sources);
	const waiting = useMemo<Waiting[]>(
		() =>
			[
				...own.map((ask): Waiting => ({ kind: "card", key: ask.id, ts: ask.ts, ask })),
				...teammates.map((ask): Waiting => ({ kind: "teammate", key: ask.key, ts: ask.event.ts, ask })),
			].sort((a, b) => a.ts - b.ts),
		[own, teammates],
	);

	/* Which is open is the card, not its place in the list. With nothing left waiting it closes, and does not open by itself for the next one. */
	const [openKey, setOpenKey] = useState<string | null>(null);
	const any = waiting.length > 0;
	useEffect(() => {
		if (!any) setOpenKey(null);
	}, [any]);
	const found = openKey === null ? -1 : waiting.findIndex((one) => one.key === openKey);
	const index = Math.max(found, 0);
	const shown = openKey !== null && any ? waiting[index]! : null;

	/* The card under the keys changed without the person moving it: the one they answered left.
	 * Held before the screen is drawn, so no press lands on the new card's keys first. */
	const [held, setHeld] = useState(false);
	const last = useRef<{ key: string | null; moved: boolean }>({ key: null, moved: false });
	const shownKey = shown?.key ?? null;
	useLayoutEffect(() => {
		const before = last.current;
		last.current = { key: shownKey, moved: false };
		const slid = before.key !== null && shownKey !== null && before.key !== shownKey && !before.moved;
		if (!slid) {
			setHeld(false);
			return;
		}
		setHeld(true);
		const timer = setTimeout(() => setHeld(false), SLIDE_MS);
		return () => clearTimeout(timer);
	}, [shownKey]);
	const show = useCallback((key: string | null) => {
		if (key !== last.current.key) last.current.moved = true;
		setOpenKey(key);
	}, []);

	const openAskTo = useCallback(
		(to: { id: string; name: string }) => {
			const asks = waiting.filter((one) => one.kind === "teammate");
			const card = asks.find((one) => one.ask.event.teammateAsk?.toId === to.id || one.ask.event.teammateAsk?.toName === to.name) ?? asks[0];
			if (card !== undefined) show(card.key);
		},
		[waiting, show],
	);

	const above =
		shown === null ? null : (
			<div className="composer-ask">
				{waiting.length > 1 && (
					<div className="composer-ask-head">
						<span>
							{index + 1} of {waiting.length}
						</span>
						<button type="button" className="composer-ask-next" onClick={() => show(waiting[(index + 1) % waiting.length]?.key ?? null)}>
							Next
						</button>
					</div>
				)}
				{/* Every key under a card that just slid in is dead for a moment, whatever kind of card it
				    is: disabled as the fieldset makes them, and a press caught before it reaches one. */}
				<fieldset className="ask-hold" disabled={held} onClickCapture={held ? swallow : undefined}>
					{shown.kind === "teammate" ? (
						<TeammateAskCard key={shown.key} deskId={shown.ask.deskId} personaId={shown.ask.personaId} event={shown.ask.event} />
					) : (
						<InboxRows.Provider value={askRows}>
							<AskCard key={shown.key} ask={shown.ask} personaId={personaId} thread={dmOf(personaId)} ownerName={ownerName} ownerHash={ownerHash} onOpenScreen={onOpenScreen} people={people} />
						</InboxRows.Provider>
					)}
				</fieldset>
			</div>
		);

	const first = waiting[0];
	const work =
		first === undefined
			? undefined
			: {
					// Open, the card above says the question; the strip only says what state it is.
					activity: {
						phase: "blocked" as const,
						word:
							waiting.length > 1
								? `${waiting.length} things need you`
								: shown !== null
									? "Needs you"
									: `Needs you · ${first.kind === "teammate" ? askLine(first.ask.event, ownerName) : askLine(first.ask, ownerName)}`,
					},
					sleeping: false as const,
					open: shown !== null,
					onToggle: () => show(shown === null ? first.key : null),
				};
	return { work, above, openAskTo };
}
