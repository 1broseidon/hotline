import { type ReactNode, type ComponentProps, memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Attachment, Persona, TranscriptEvent } from "../generated/contract";
import { type Activity, awaitingSubagents, isWorking, shownState } from "../activity";
import { nameIn } from "../threadRows";
import { openComputer, useComputerViewer } from "../computer";
import { WarningIcon } from "../icons";
import { type Call as CallSession, useCall, useCallSnapshot } from "../voice/call";
import { carry } from "../serverFiles";
import { sends, unlanded, useReturned, useSends } from "../sends";
import { dmOf, useThread } from "../tape";
import { useAsides, withAsides } from "../asides";
import { inboxWork, itemsOf, useInbox } from "../inbox";
import { usePeople } from "../avatars";
import { glowOf } from "../bubbles";
import { Avatar } from "../ui/Avatar";
import { Band } from "../ui/Band";
import { wire, type RosterEntry } from "../wire";
import { BrowserPip } from "./BrowserPip";
import { CallStatus } from "./Call";
import { Composer, isDown } from "./Composer";
import { PillRow } from "./NamePill";
import { Starters, untouched } from "./Starters";
import { AskCard, askLine, nextLapse, openAsks } from "./transcript/AskCard";
import { collaborationAsk } from "./transcript/Asks";
import { InboxRows } from "./transcript/InboxLines";
import { reactionQuote, Transcript, type ReactTarget, type ReplyTarget, type ThreadRef } from "./Transcript";

/**
 * One teammate's conversation: the band, with the count key that opens the
 * conversation's menu, the transcript and the composer. A refusal from the
 * menu's Model page comes back up as `said` for the conversation to say.
 * Keyed by teammate above, so switching
 * tears the tape subscription down and puts up another rather than folding
 * two conversations into one column.
 *
 * A teammate is always there. Whether a session is up behind them is
 * plumbing the band never reports: the one state it shows is the beat
 * while they work, and a message to a resting teammate starts the session
 * on its way. Stopping is the one deliberate act, under More.
 */
/** The words and files a refused send hands back to the composer. `merge` puts them ahead of what has been typed since, rather than over it. */
export type Refill = { text: string; attachments: Attachment[]; nonce: number; merge?: boolean };

/**
 * The person's line as `session.prompt` takes it: the message it answers,
 * the inbox item it follows up on (Ask a follow-up), and its files, each
 * only when there is one.
 */
export function promptOf(personaId: string, text: string, quoted: { reply: ReplyTarget | null; about: { aboutItem: string } | null }, attachments: Attachment[]) {
	return {
		personaId,
		text,
		...(quoted.reply !== null ? { replyTo: quoted.reply.eventId } : {}),
		...(quoted.about !== null ? { aboutItem: quoted.about.aboutItem } : {}),
		...(attachments.length > 0 ? { attachments } : {}),
	};
}

/**
 * What the inbox pane beside the conversation asks of it, at `at`: Ask a
 * follow-up, which quotes a topic in the message box so the person's next
 * line follows up on its item (`aboutItem`), or Go to the card, which
 * opens the card that lets a held message to `to` in.
 */
export type FromPane = { at: number } & ({ kind: "follow"; aboutItem: string; quote: string } | { kind: "card"; to: string } | { kind: "loop"; text: string });

export function Conversation({
	entry,
	roster,
	said,
	focus,
	onOpenThread,
	onOpenThreadList,
	onOpenInboxItem,
	onOpenWork,
	workOpen,
	dock,
	fromPane,
	onCall,
	onHangUp,
	callBar,
	onProviders,
	menuKey,
	pill,
}: {
	/** The count key that opens the conversation's menu, at the band's right. */
	menuKey?: ReactNode;
	/** The pill centred in the band: the teammate's face and name (`NamePill`). */
	pill?: ReactNode;
	entry: RosterEntry;
	/** Rings this teammate, where the desk can put a call through to them. */
	onCall?: (() => void) | undefined;
	/** Ends the call, while one with this teammate is live. */
	onHangUp?: (() => void) | undefined;
	/** The call strip, which hangs under the band while a call is on. */
	callBar?: ReactNode;
	/** Opens Settings › Providers, where a teammate with no provider is fixed. */
	onProviders(): void;
	roster: RosterEntry[];
	/** What the band's model or effort picker was refused with, or nothing. */
	said: string | null;
	focus: { eventId: string; at: number } | null;
	/** Opens a thread, of any kind, in the conversation's place. */
	onOpenThread(thread: ThreadRef): void;
	/** Opens the menu's All threads page. */
	onOpenThreadList(): void;
	/** Opens one inbox item on the menu's inbox page. */
	onOpenInboxItem(itemId: string): void;
	/** Opens a turn's path and steps, a page of the menu; see Transcript's `onOpenWork`. */
	onOpenWork(blockId: string | null): void;
	/** Which turn's path is open in the menu, if any. */
	workOpen: string | null | undefined;
	/** The peek: a turn of work as a glance, standing up out of the composer over the conversation. */
	dock?: ReactNode;
	/** What the inbox pane beside it last asked: a follow-up quoted in the message box, or a card opened. */
	fromPane?: FromPane | undefined;
}) {
	const { persona, session } = entry;
	/* A turn open only for its subagents reads as done; see `shownState`. */
	const state = shownState(session);
	const people = usePeople(roster);
	const personaId = persona.id;
	const { events, streaming, loaded, pulling, more: olderOnDesk, earlier } = useThread(dmOf(personaId));
	const [replying, setReplyingTo] = useState<ReplyTarget | null>(null);
	/* The inbox topic the next line follows up on, quoted over the message box; one quote at a time. */
	const [following, setFollowing] = useState<{ aboutItem: string; quote: string } | null>(null);
	const setReplying = useCallback((target: ReplyTarget | null) => {
		setReplyingTo(target);
		if (target !== null) setFollowing(null);
	}, []);
	/* What was said, from the moment it was said. The core writes the line
	 * only once a session is up, and starting one is a second or two in which
	 * a composer that has already emptied looks like it did nothing. */
	const convSends = useSends(personaId);
	const saying = convSends.lines.length > 0;
	const [refill, setRefill] = useState<Refill | null>(null);
	const [draftHasContent, setDraftHasContent] = useState(false);
	/* A refusal the core handed up: a chapter that would not open, a message
	 * that would not send. The band is the one place with room for a sentence. */
	const [refused, setRefused] = useState<string | null>(null);
	/* The mark at work, carried in the composer's bottom row rather than on a card of its own. */
	const [mark, setMark] = useState<{ activity: Activity; sleeping: boolean } | null>(null);
	/* The cards waiting on the person, answered from the composer: which is open there, or none.
	 * With nothing left waiting it closes, and does not open by itself for the next one. */
	const [clock, setClock] = useState(() => Date.now());
	const lapseAt = nextLapse(events, clock);
	useEffect(() => {
		// A card with a time limit stops waiting when it runs out, tape or no tape.
		if (lapseAt === undefined) return;
		const timer = setTimeout(() => setClock(Date.now()), Math.min(Math.max(lapseAt - Date.now(), 0) + 5, 2 ** 31 - 1));
		return () => clearTimeout(timer);
	}, [lapseAt]);
	const asks = useMemo(() => openAsks(events, clock), [events, clock]);
	/* Which card is open is the card, not its place in the list: the list
	 * shrinks from the front as cards settle, and the panel stays on the one
	 * being read. When that one settles it falls to the first still waiting. */
	const [askId, setAskId] = useState<string | null>(null);
	const anyAsk = asks.length > 0;
	useEffect(() => {
		if (!anyAsk) setAskId(null);
	}, [anyAsk]);
	const found = askId === null ? -1 : asks.findIndex((one) => one.id === askId);
	const askIndex = Math.max(found, 0);
	const asking = askId !== null && asks.length > 0 ? asks[askIndex]! : null;

	/* A teammate that is not running is started on the way, and the words
	 * wait for it: a start that is refused is the reason shown, where a send
	 * racing it could only say the teammate is not running. Sends that ask
	 * while a start is out share it. It is made again when the teammate goes
	 * down or comes up, not for every state between: every row is handed
	 * `react`, which is made of this, and a turn starting or ending would
	 * draw them all again. */
	const down = isDown(session.state);
	const startThen = useCallback(
		<T,>(then: () => Promise<T>): Promise<T> =>
			(down ? sends.once(`start:${personaId}`, () => wire.command("session.start", { personaId })) : Promise.resolve()).then(then),
		[personaId, down],
	);
	const send = useCallback(
		(text: string, attachments: Attachment[]) => {
			const answered = replying;
			const about = following;
			setReplying(null);
			setFollowing(null);
			sends.send(personaId, { text, attachments, ...(answered ? { reply: answered } : {}), ...(about ? { about } : {}) }, () =>
				// On a desk on a server, what is attached goes up first.
				startThen(() => carry(attachments)).then((carried) =>
					wire.command("session.prompt", promptOf(personaId, text, { reply: answered, about }, carried)),
				),
			);
		},
		[personaId, replying, following, startThen, setReplying],
	);
	/* Words a refused send gives back, from this conversation or from a
	 * visit to another teammate that ended before the refusal came. */
	useReturned(personaId, (back) => {
		setRefill({ text: back.text, attachments: back.attachments, nonce: back.nonce, merge: true });
		if (back.reply !== undefined) setReplying(back.reply);
		if (back.about !== undefined) setFollowing(back.about);
	});
	useEffect(() => sends.landed(personaId, events), [personaId, events]);
	/* What the teammate's threads and colleagues told it, drawn as quiet lines
	 * at their times; the core never writes them into this conversation. */
	const asides = useAsides(personaId, entry);
	const told = useMemo(() => withAsides(events, asides ?? [], olderOnDesk), [events, asides, olderOnDesk]);
	/* What the card in the composer names when a colleague's message prompted it. */
	const inbox = useInbox(personaId);
	const askRows = useMemo(() => {
		const items = itemsOf(inbox);
		return { items, work: inboxWork(items), onOpen: onOpenInboxItem };
	}, [inbox, onOpenInboxItem]);
	/* The work threads at work now, by the roster: what a handoff's line counts as under way. */
	// Every teammate's: work a sent item started runs in its receiver's thread, and the sender's row says so too.
	const workingIds = roster.flatMap((one) => (one.sides ?? []).filter((side) => side.working).map((side) => side.sideId)).join(" ");
	const workingSides = useMemo(() => (workingIds === "" ? [] : workingIds.split(" ")), [workingIds]);
	/* The line the core will write, standing in until it does: the same words
	 * at or after the moment they were sent. */
	const shown = useMemo(() => {
		const waiting = unlanded(convSends.lines, events);
		if (waiting.length === 0) return told;
		return [
			...told,
			...waiting.map((line) => ({
				kind: "user" as const,
				id: `saying:${line.id}`,
				ts: line.at,
				text: line.text,
				...(line.reply !== undefined ? { replyTo: line.reply.eventId } : {}),
			})),
		];
	}, [events, told, convSends.lines]);
	/* A reaction is a line of its own, the shape the phone sends: the quoted
	 * line and the emoji, answering it. The teammate reads it as a reply; both
	 * windows fold it onto the bubble. */
	const react = useCallback(
		(target: ReactTarget, emoji: string) => {
			void startThen(() =>
				wire.command("session.prompt", { personaId, text: `${reactionQuote(target.text)}\n\n${emoji}`, replyTo: target.eventId }),
			)
				.then(() => setRefused(null))
				.catch((error: unknown) => setRefused(error instanceof Error ? error.message : String(error)));
		},
		[personaId, startThen],
	);
	// The composer's Interrupt and Esc redirect the turn; they are never the person's Stop of a colleague's answer.
	const cancel = useCallback(() => void wire.command("session.cancel", { personaId, interrupt: true }), [personaId]);
	/* The first conversation, before a word: what the starter card reads.
	 * A line on its way (`saying`) already ends it. */
	const fresh = loaded && !saying && untouched(events, olderOnDesk);

	// Escape clears a quote that is up even when the field is not focused.
	// Chips are put down first, on the window in capture, so this listener
	// does not also drop the quote on the same press.
	useEffect(() => {
		if (replying === null && following === null) return;
		const onKey = (event: KeyboardEvent) => {
			if (event.key !== "Escape") return;
			setReplying(null);
			setFollowing(null);
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [replying, following, setReplying]);
	/* The inbox pane's Ask a follow-up quotes its topic here; its Go to the card opens that card above the message box. */
	const paneAt = fromPane?.at;
	// biome-ignore lint/correctness/useExhaustiveDependencies: each ask from the pane is acted on once, when it is made.
	useEffect(() => {
		if (fromPane === undefined) return;
		if (fromPane.kind === "follow") {
			setReplying(null);
			setFollowing({ aboutItem: fromPane.aboutItem, quote: fromPane.quote });
			return;
		}
		if (fromPane.kind === "loop") {
			setReplying(null);
			setFollowing(null);
			setRefill({ text: fromPane.text, attachments: [], nonce: fromPane.at, merge: true });
			return;
		}
		const to = nameIn(roster, [], fromPane.to);
		const collab = asks.filter((ask) => ask.kind === "permission" && collaborationAsk(ask) !== undefined);
		const card = collab.find((ask) => ask.kind === "permission" && collaborationAsk(ask)?.to === to) ?? collab[0];
		if (card !== undefined) setAskId(card.id);
	}, [paneAt]);

	// A computer the teammate starts in a turn is looked for again when the
	// turn moves or its setup ends, not only at the key's slow tick.
	const screen = useComputerViewer(personaId, persona.computer?.enabled ?? false, `${session.state}|${pulling === null}`);
	const openScreen = useMemo(
		() => (screen === undefined ? undefined : () => void openComputer(personaId, persona.name, screen)),
		[screen, personaId, persona.name],
	);
	const askPanel =
		asking === null ? null : (
			<div className="composer-ask">
				{asks.length > 1 && (
					<div className="composer-ask-head">
						<span>
							{askIndex + 1} of {asks.length}
						</span>
						<button type="button" className="composer-ask-next" onClick={() => setAskId(asks[(askIndex + 1) % asks.length]?.id ?? null)}>
							Next
						</button>
					</div>
				)}
				<InboxRows.Provider value={askRows}>
					<AskCard key={asking.id} ask={asking} personaId={personaId} thread={dmOf(personaId)} ownerName={persona.name} ownerHash={persona.avatar?.hash} onOpenScreen={openScreen} people={people} />
				</InboxRows.Provider>
			</div>
		);
	// Stable across renders, so the transcript's rows can skip a render while a reply streams.
	const retryMessage = useCallback(
		(message: Extract<TranscriptEvent, { kind: "user" }>) => {
			setRefill({ text: message.text, attachments: message.attachments ?? [], nonce: Date.now() });
			const original = events.find((event) => event.id === message.replyTo);
			setReplying(message.replyTo ? { eventId: message.replyTo, text: original && "text" in original ? original.text : "Earlier message" } : null);
		},
		[events, setReplying],
	);
	/* The band says what just happened: a session error, or a refusal of
	 * something that was asked for. Why the previous chapter cannot be
	 * reopened is a standing fact rather than an event, so it stays on the
	 * greyed menu item, read at the moment somebody goes looking for it. */

	const notice = session.error !== undefined && session.error !== "" ? session.error : (said ?? refused ?? convSends.notice);
	return (
		<section className="conversation pane" data-glow={glowOf(persona.bubble, persona.id)} aria-label={`Conversation with ${persona.name}`}>
			{/* The band floats over the conversation, which scrolls under its keys, and a refusal hangs under it. */}
			<div className={callBar === undefined ? "float-head" : "contents"}>
				<ConversationBand {...{ entry, roster, callBar, menuKey, pill }} />
				{notice !== null && (
					<p role="status" className="flex shrink-0 items-center gap-2 bg-danger-soft px-4 py-1.5 text-sm text-ink">
						<WarningIcon className="shrink-0 text-danger" />
						<span className="min-w-0 flex-1 selectable">{notice}</span>
					</p>
				)}
			</div>

			<div className="relative flex min-h-0 flex-1 flex-col">
				<Transcript
					personaId={personaId}
					name={persona.name}
					goal={persona.goal}
					people={people}
					events={shown}
					streaming={session.quietInbox ? [] : streaming}
					live={isWorking(session)}
					waiting={!session.quietInbox && awaitingSubagents(session)}
					words={session.quietInbox ? undefined : entry.activity}
					onMark={setMark}
					workingCalls={entry.workingCalls}
					workingSides={workingSides}
					focus={focus}
					onReply={setReplying}
					onReact={react}
					more={olderOnDesk}
					onEarlier={earlier}
					{...(!draftHasContent ? { onRetryMessage: retryMessage } : {})}
					{...(openScreen !== undefined ? { onOpenScreen: openScreen } : {})}
					onOpenThread={onOpenThread}
					onOpenThreads={onOpenThreadList}
					onOpenInboxItem={onOpenInboxItem}
					onOpenWork={onOpenWork}
					workOpen={workOpen}
					onProviders={onProviders}
				/>
				<BrowserPip personaId={personaId} name={persona.name} view={session.browser} />
				{fresh && (
					<div className="relative shrink-0 px-6">
						<Starters persona={persona} onPick={(text) => setRefill({ text, attachments: [], nonce: Date.now() })} />
					</div>
				)}
				<Composer
					{...(asking !== null
						? { above: askPanel }
						: dock !== undefined
							? { above: <div className="work-dock">{dock}</div> }
							: {})}
					{...(asks.length > 0
						? {
								work: {
									// Open, the card above says the question; the strip only says what state it is.
									activity: {
										phase: "blocked" as const,
										word: asks.length === 1 ? (asking !== null ? "Needs you" : `Needs you · ${askLine(asks[0]!, persona.name)}`) : `${asks.length} things need you`,
									},
									sleeping: false,
									open: asking !== null,
									onToggle: () => setAskId((open) => (open === null ? (asks[0]?.id ?? null) : null)),
								},
							}
						: mark !== null
							? {
									work: {
										...mark,
										// The running turn's path, in the pane: the same press as the line under a reply.
										open: workOpen === null,
										onToggle: () => onOpenWork(null),
									},
								}
							: {})}
					onDraftChange={setDraftHasContent}
					personaId={personaId}
					name={persona.name}
					state={state}
					replyQuote={following?.quote ?? replying?.text ?? null}
					{...(following !== null ? { quoteLead: "Following up on " } : {})}
					onSend={send}
					onCall={onCall}
					onHangUp={onHangUp}
					{...(refill !== null ? { refill } : {})}
					focused={fresh}
					onCancel={cancel}
					onClearReply={() => {
						setReplying(null);
						setFollowing(null);
					}}
				/>
			</div>
		</section>
	);
}

/**
 * The conversation's band, floating over it (owner, 2026-11-29): the pill
 * centred over the column, the teammate's face and name and what must not be
 * missed, and the count key that opens the conversation's menu at the right,
 * both in the phone's shape. On a call to this teammate the call's card stands there in their
 * place, its face leading it, and the band under it keeps the menu's key. It
 * follows room state, independently of streamed body changes.
 */
const ConversationBand = memo(function ConversationBand({
	entry, roster, callBar, menuKey, pill,
}: Pick<ComponentProps<typeof Conversation>, "entry" | "roster" | "callBar" | "menuKey" | "pill">) {
	const { persona } = entry;
	// The call on the line, when it is to this teammate: its face then leads the call card.
	const liveCall = useCall();
	const ourCall = callBar !== undefined && liveCall !== null && liveCall.target?.personaId === persona.id ? liveCall : null;
	if (ourCall === null && callBar === undefined)
		return (
			<Band floating>
				<PillRow pill={pill} right={menuKey} />
			</Band>
		);
	return (
			<div className="call-head" data-face={ourCall !== null ? "" : undefined}>
				{/* On a call to this teammate its face grows to the card's full height, ringed. */}
				{ourCall !== null && <CallFace call={ourCall} persona={persona} />}
				<Band>
					{ourCall !== null ? <CallStatus call={ourCall} roster={roster} /> : pill}
					<span className="min-w-0 flex-1" />
					{menuKey}
				</Band>
				{callBar}
			</div>
	);
});

/**
 * On a call to this teammate its face fills the call card's height beside
 * the name and the call's row, ringed green while the line is live and
 * swelling with the voice (dim while held or ending), so nothing else on the
 * card needs to show who it is. The level is set straight from the call,
 * sixty times a second, without re-rendering.
 */
function CallFace({ call, persona }: { call: CallSession; persona: Persona }) {
	const phase = useCallSnapshot(call).phase;
	const ring = useRef<HTMLSpanElement>(null);
	useEffect(() => call.watchLevel((level) => ring.current?.style.setProperty("--level", level.toFixed(3))), [call]);
	return (
		<span ref={ring} className="call-face" data-phase={phase}>
			<Avatar id={persona.id} name={persona.name} size={56} hash={persona.avatar?.hash} />
		</span>
	);
}
