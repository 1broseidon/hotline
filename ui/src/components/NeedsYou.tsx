import { type MouseEvent, type ReactNode, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { avatarReadOn, type Person } from "../avatars";
import { type DeskAsk, isTeammateAsk, type PermissionCard, useDeskAsks, useFullSeats, waitingSources } from "../deskAsks";
import { deskTagName, useLinkNames } from "../deskLinks";
import { useWorkAsks, type WorkAsk } from "../deskWork";
import { activeDeskId } from "../desks";
import { useSpaceDesks } from "../spaces";
import type { TranscriptEvent } from "../generated/contract";
import { dmOf } from "../tape";
import type { RosterEntry } from "../wire";
import { ElsewhereCard } from "./ElsewhereCard";
import { type Ask, AskCard, askLine, nextLapse, openAsks, waits } from "./transcript/AskCard";
import { type AskFace, TeammateAskCard } from "./transcript/Asks";
import { InboxRows, type InboxRowsContext } from "./transcript/InboxLines";
import { WorkAskCard } from "./WorkAskCard";

/**
 * One thing waiting on the person in the Needs you line: a card of the
 * open conversation, one of any other conversation on any desk the window
 * shows (a teammate's ask of another, or any other card), or a teammate on
 * another desk asking to work on one of them.
 */
type Waiting = { key: string; ts: number } & (
	| { kind: "card"; ask: Ask }
	| { kind: "teammate"; ask: DeskAsk & { event: PermissionCard } }
	| { kind: "elsewhere"; ask: DeskAsk }
	| { kind: "work"; ask: WorkAsk }
);

/** A teammate's ask to work on a desk, as the collapsed line says it. */
function workAskLine(ask: WorkAsk): string {
	return `${ask.ask.name} wants to work on another desk`;
}

/** Another conversation's card, as the collapsed line says it: whose it is first. */
function elsewhereLine(ask: DeskAsk, entry: RosterEntry | undefined): string {
	const name = entry?.persona.name ?? "";
	const line = askLine(ask.event, name);
	return name === "" || line.startsWith(name) ? line : `${name}: ${line}`;
}

/** How long the keys stay dead under a card that slid into an answered one's place, or that changed under them. */
export const SLIDE_MS = 600;

/** What a card under the keys says, so a change to it is seen: a teammate's ask gains an ask, or loses one. */
function contentOf(waiting: Waiting): string {
	if (waiting.kind === "work") return `${waiting.key}\u0000${waiting.ask.ask.more}`;
	if (waiting.kind !== "teammate") return waiting.key;
	const ask = waiting.ask.event.teammateAsk;
	return `${waiting.ask.event.title}\u0000${ask?.asks ?? 1}\u0000${(ask?.titles ?? []).join("\u0000")}`;
}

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
 * conversation's own cards, and every other card waiting on any desk in the
 * window (`rosters`, each desk's teammates), oldest first, so each is
 * answered from whichever conversation is open. One shows at a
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
	onOpenAsk,
}: {
	personaId: string;
	ownerName: string;
	ownerHash?: string | undefined;
	events: readonly TranscriptEvent[];
	rosters: Readonly<Record<string, readonly RosterEntry[]>>;
	people?: ReadonlyMap<string, Person> | undefined;
	askRows: InboxRowsContext;
	onOpenScreen?: (() => void) | undefined;
	/** Opens the conversation another teammate's card is in, on its desk. */
	onOpenAsk?: ((ask: DeskAsk) => void) | undefined;
}): NeedsYouLine {
	/* A card with a time limit stops waiting when it runs out, tape or no tape. */
	const [clock, setClock] = useState(() => Date.now());
	const own = useMemo(() => openAsks(events, clock).filter((ask) => !isTeammateAsk(ask)), [events, clock]);
	/* The conversations to read: those with a card waiting, on desks this window has a
	 * desk or owner seat on (`useFullSeats` says why not a companion's), and always the
	 * open one, whose tape the conversation already reads. */
	const desks = useSpaceDesks();
	const fullSeats = useFullSeats(desks.map((desk) => desk.id));
	const openDesk = activeDeskId();
	const sources = useMemo(
		() => [
			...waitingSources(rosters).filter((source) => fullSeats.has(source.deskId) && desks.some((desk) => desk.id === source.deskId)),
			...(openDesk === null ? [] : [{ deskId: openDesk, personaId }]),
		],
		[rosters, fullSeats, openDesk, personaId, desks],
	);
	const everywhere = useDeskAsks(sources);
	const lapseAt = nextLapse([...events, ...everywhere.map((ask) => ask.event)], clock);
	useEffect(() => {
		if (lapseAt === undefined) return;
		const timer = setTimeout(() => setClock(Date.now()), Math.min(Math.max(lapseAt - Date.now(), 0) + 5, 2 ** 31 - 1));
		return () => clearTimeout(timer);
	}, [lapseAt]);
	/* The open conversation's own cards are above already, from the tape it reads. */
	const others = useMemo(
		() => everywhere.filter((ask) => waits(ask.event, clock) && (isTeammateAsk(ask.event) || !(ask.deskId === openDesk && ask.thread.kind === "dm" && ask.thread.key === personaId))),
		[everywhere, clock, openDesk, personaId],
	);
	/* A teammate's ask to work on a desk is that desk's own card too, read from every desk in the Space this window may answer it on. */
	const allDesks = useMemo(() => desks.map((desk) => desk.id), [desks]);
	const workAsks = useWorkAsks(allDesks);
	/* Which is open is the card, not its place in the list. */
	const [openKey, setOpenKey] = useState<string | null>(null);
	/* A card answered on another window or phone stays only where it is open, saying who answered it. */
	const workShown = useMemo(() => workAsks.filter((ask) => ask.answered === undefined || ask.key === openKey), [workAsks, openKey]);
	const waiting = useMemo<Waiting[]>(
		() =>
			[
				...own.map((ask): Waiting => ({ kind: "card", key: ask.id, ts: ask.ts, ask })),
				...others.map((ask): Waiting =>
					isTeammateAsk(ask.event)
						? { kind: "teammate", key: ask.key, ts: ask.event.ts, ask: { ...ask, event: ask.event } }
						: { kind: "elsewhere", key: ask.key, ts: ask.event.ts, ask },
				),
				...workShown.map((ask): Waiting => ({ kind: "work", key: ask.key, ts: ask.ts, ask })),
			].sort((a, b) => a.ts - b.ts),
		[own, others, workShown],
	);

	/* With nothing left waiting it closes, and does not open by itself for the next one. */
	const any = waiting.length > 0;
	useEffect(() => {
		if (!any) setOpenKey(null);
	}, [any]);
	const found = openKey === null ? -1 : waiting.findIndex((one) => one.key === openKey);
	const index = Math.max(found, 0);
	const shown = openKey !== null && any ? waiting[index]! : null;

	/* The keys are held a moment whenever what is under them is not what the person last
	 * asked for: another card slid into an answered one's place, or the card itself changed
	 * (an ask joined it). Which card the person asked for is kept by its key, never a flag,
	 * so a Next onto a card that had just left cannot leave the next slide unheld. Held
	 * before the screen is drawn, so no press lands on the new keys first. */
	const [held, setHeld] = useState(false);
	const asked = useRef<string | null>(null);
	const last = useRef<{ key: string | null; content: string }>({ key: null, content: "" });
	const shownKey = shown?.key ?? null;
	const shownContent = shown === null ? "" : contentOf(shown);
	useLayoutEffect(() => {
		const before = last.current;
		last.current = { key: shownKey, content: shownContent };
		const slid = shownKey !== null && before.key !== null && before.key !== shownKey && shownKey !== asked.current;
		const changed = shownKey !== null && before.key === shownKey && before.content !== shownContent;
		if (!slid && !changed) {
			setHeld(false);
			return;
		}
		setHeld(true);
		const timer = setTimeout(() => setHeld(false), SLIDE_MS);
		return () => clearTimeout(timer);
	}, [shownKey, shownContent]);
	/* Once drawn, whatever is under the keys is what the person is on, on every draw: a card
	 * they opened, or pressed Next onto just as it left, that comes back under its id is then
	 * a slide like any other, and held (Shield's second and third looks, N1 and N4). */
	useLayoutEffect(() => {
		asked.current = shownKey;
	});
	const show = useCallback((key: string | null) => {
		asked.current = key;
		setOpenKey(key);
	}, []);

	/* Where each ask is, when the window shows more than one desk, and the two faces' pictures. */
	const linkNames = useLinkNames();
	const targetName = (id: string) => {
        const target = desks.find((one) => one.id === id);
        if (!target || (target.state && target.state !== "open")) return "";
        const name = deskTagName(target, linkNames);
        if (!name.trim()) return "";
        return desks.some((one) => one.id !== id && deskTagName(one, linkNames) === name) ? `${name} (${id})` : name;
    };
    const deskTag = (deskId: string) => (desks.length > 1 ? deskTagName(desks.find((one) => one.id === deskId), linkNames) : undefined);
	const entryOf = (ask: DeskAsk) => rosters[ask.deskId]?.find((entry) => entry.persona.id === ask.personaId);
	const faceOf = (deskId: string, personaId: string): AskFace | undefined => {
		// A teammate of a linked desk is `deskId/personaId`: its picture is that desk's, when the window shows it.
		const at = personaId.indexOf("/");
		const [desk, id] = at > 0 ? [personaId.slice(0, at), personaId.slice(at + 1)] : [deskId, personaId];
		const hash = rosters[desk]?.find((entry) => entry.persona.id === id)?.persona.avatar?.hash;
		if (hash === undefined) return undefined;
		return { hash, ...(desk !== activeDeskId() ? { read: avatarReadOn(desk) } : {}) };
	};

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
					{shown.kind === "work" ? (
						<WorkAskCard key={shown.key} ask={shown.ask} desk={targetName(shown.ask.on)} />
					) : shown.kind === "teammate" ? (
						<TeammateAskCard
							key={shown.key}
							deskId={shown.ask.deskId}
							thread={shown.ask.thread}
							event={shown.ask.event}
							desk={deskTag(shown.ask.deskId)}
							faces={{
								from: faceOf(shown.ask.deskId, shown.ask.event.teammateAsk?.fromId ?? ""),
								to: faceOf(shown.ask.deskId, shown.ask.event.teammateAsk?.toId ?? ""),
							}}
						/>
					) : shown.kind === "elsewhere" ? (
						<ElsewhereCard key={shown.key} ask={shown.ask} entry={entryOf(shown.ask)} desk={deskTag(shown.ask.deskId)} onOpen={onOpenAsk} />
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
									: `Needs you · ${first.kind === "work" ? workAskLine(first.ask) : first.kind === "teammate" ? askLine(first.ask.event, ownerName) : first.kind === "elsewhere" ? elsewhereLine(first.ask, entryOf(first.ask)) : askLine(first.ask, ownerName)}`,
					},
					sleeping: false as const,
					open: shown !== null,
					onToggle: () => show(shown === null ? first.key : null),
				};
	return { work, above, openAskTo };
}
