import { ErrorCard } from "./ErrorCard";
import { memo, type ReactNode, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { DeliveryCause, ThreadId, TranscriptEvent } from "../generated/contract";
import { type Block, type CallLink, type ScheduledEvent, type Step, groupCalls, groupInbox, groupScheduled, groupSent, isRunLink, withoutUnsaidTurns } from "../scheduledRuns";
import { inboxWork, itemsOf, useInbox } from "../inbox";
import { ArrowDownIcon, ChevronDownIcon, ChevronRightIcon, ClockIcon, WarningIcon } from "../icons";
import { dmOf, type Streaming } from "../tape";
import { handedIn, handoffsUnderway, namesSaid, threadOfLink } from "../links";
import { type WorkMark, activityOf } from "../activity";
import { StatusPill } from "./StatusPill";
import type { Person } from "../avatars";
import { Avatar } from "../ui/Avatar";
import { Scroll } from "../ui/Scroll";
import { failedLast } from "../retryTurn";
import { wire } from "../wire";
import {
	blockId,
	deliveryLine,
	deliveryMissed,
	foldReactions,
	heardOnce,
	keepBlocks,
	peerLine,
	quotedLine,
	retryForNotice,
	type Run,
	type Side,
	sideOf,
	superseded,
	toBlocks,
	withStreaming,
} from "../transcriptFolds";
import { fly, useCadence, useLanding, useScrollToEvent, useSleep, useSteady } from "./transcript/hooks";
import { Steps } from "./transcript/Steps";
import { AgentSay, type Quote, type ReactTarget, type ReplyTarget, UserBubble } from "./transcript/Bubbles";
import type { SentItem } from "./SentFile";
import { LinkRow } from "./transcript/LinkRow";
import { Plan } from "./transcript/Plan";
import { CredentialAsk } from "./transcript/CredentialAsk";
import { CookieAskCard } from "./transcript/CookieAskCard";
import { SecretUseAsk } from "./transcript/SecretUseAsk";
import { ExchangePaused, HumanAction, PasskeyAskCard, Permission, QuietPaused, SettledAsk } from "./transcript/Asks";
import { askLine, waits } from "./transcript/AskCard";
import { ComputerFrame } from "./transcript/ComputerFrame";
import { AnswerUnderFace, AsideLine } from "./transcript/AsideLine";
import { heightOf } from "./transcript/rowWindow";
import { useRowWindow } from "./transcript/useRowWindow";
import { ChapterOrigin, InboxRows, InboxSentRow, Prompted } from "./transcript/InboxLines";
import { RefusalLine } from "./transcript/RefusalLine";
import { chapterOrigins, foldRefusals, isChapter, layRows, stepsOrigins, type TurnOrigin, tsOf, turnOrigins } from "../tapeRows";

/* What the transcript's importers read from here, wherever it now lives. */
export {
	deliveryLine,
	deliveryMissed,
	foldReactions,
	peerLine,
	reactionQuote,
	retryForNotice,
	runEnding,
	stepRuns,
	superseded,
	turnCauseLine,
} from "../transcriptFolds";
export { StepRows } from "./transcript/Steps";
export { SaidAloud, type ReactTarget, type ReplyTarget } from "./transcript/Bubbles";

/** Where a row stands in the column, the scroll aside. */
function placeOf(el: HTMLElement, row: HTMLElement): number {
	return row.getBoundingClientRect().top - el.getBoundingClientRect().top + el.scrollTop;
}

/** How long after the person's wheel, touch, key or scrollbar a scroll is still theirs. */
const REACH_MS = 250;
/** Keys that scroll the conversation when it has focus. */
const SCROLL_KEYS = new Set(["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " "]);

/** How near the top a scroll asks for the page above. */
const EARLIER_SLACK = 600;

/** Slack under the latest line that still counts as following the conversation. */
const PIN_SLACK = 80;

/**
 * The conversation, and only the conversation.
 *
 * Drawn the way a messages app draws a 1:1: their words in bubbles on the
 * left, yours on the right, a run from one side tightening its corners.
 * Nothing streams. A friend's reply arrives whole; while it is on its way
 * the mark floats above the composer, at work, with one word for what kind
 * of work. The machinery an agent runs on is folded, not hidden: what
 * happened between two messages is one quiet caption with a count, and any
 * row in it opens on a press. A transcript that lies about what happened is
 * not worth having.
 *
 * Imported tapes also hold permission cards, plans, peer markers, hands-to-
 * human and computer frames. A card with no decision is live: answering it
 * writes through the tape, so the buttons go away when the room supersedes
 * the line.
 */
export function Transcript({
	personaId,
	name,
	avatarHash,
	goal,
	people,
	events,
	streaming,
	live,
	waiting = false,
	words,
	workingCalls,
	workingSides,
	focus,
	onReply,
	onReact,
	onRetryMessage,
	onOpenThread,
	onOpenThreads,
	onOpenInboxItem,
	onOpenScreen,
	onOpenWork,
	workOpen,
	onProviders,
	onStop,
	onMark,
	thread,
	more = false,
	onEarlier,
	opener = false,
	readOnly = false,
}: {
	personaId: string;
	/**
	 * The conversation's opener stands under the tape (Starters): an empty
	 * tape is left blank for it rather than drawing its own face and goal.
	 */
	opener?: boolean;
	/**
	 * The conversation is kept to be read and nobody is there to hear an
	 * answer (an archived teammate's): a card still waiting is drawn as its
	 * one resting line, "Not answered", with no keys, and a failed turn
	 * offers no second run.
	 */
	readOnly?: boolean;
	/** Which thread this is, so a card is answered to it; the teammate's main conversation when unset. */
	thread?: ThreadId;
	name: string;
	/** The teammate's picture, when it has one. */
	avatarHash?: string | undefined;
	/** What the teammate is for: said under its name before anything else is. */
	goal?: string | undefined;
	/** Every teammate by id, for the colleagues a line names. */
	people?: ReadonlyMap<string, Person> | undefined;
	events: TranscriptEvent[];
	streaming: Streaming[];
	/** A turn is running: the mark is up, above the composer. */
	live: boolean;
	/**
	 * The turn is open only for the teammate's subagents (`awaitingSubagents`):
	 * not live, and no line stands under its steps until it truly ends.
	 */
	waiting?: boolean;
	/**
	 * The words beside the mark, from the teammate's roster row (`activity`),
	 * on its main conversation. Not working, words still there are its helpers
	 * at work: the mark stays up, at rest, beside them.
	 */
	words?: string | undefined;
	/** Call thread IDs with a turn in flight, from the roster. */
	workingCalls?: readonly string[] | undefined;
	/** Work thread IDs running a turn or with a line waiting for one, from the roster. */
	workingSides?: readonly string[] | undefined;
	/** A search hit to land on. `at` is a nonce so picking the same id twice still jumps. */
	focus: { eventId: string; at: number } | null;
	onReply?(target: ReplyTarget): void;
	/** An emoji on a teammate's line, sent the way the phone sends one. */
	onReact?(target: ReactTarget, emoji: string): void;
	onRetryMessage?(message: Extract<TranscriptEvent, { kind: "user" }>): void;
	/** Opens a thread a line stands for in the right-hand pane: a link, a peer line or a delivery. */
	onOpenThread?(thread: ThreadRef): void;
	/**
	 * Opens the teammate's threads in the pane. Given only for the person's
	 * own conversation with it, which keeps one line for work colleagues
	 * handed it rather than a line each.
	 */
	onOpenThreads?(): void;
	/** Opens an inbox item in the right-hand pane: a message the teammate sent, or one it sorted. */
	onOpenInboxItem?: ((itemId: string) => void) | undefined;
	/** The teammate's desktop, only while one is running: opens it in a window of its own. */
	onOpenScreen?(): void;
	/**
	 * Opens a turn's work in the pane beside the conversation: a run of
	 * steps by its block id, or `null` for the turn running now. Without it
	 * the steps open in place, as a thread or a run draws them.
	 */
	onOpenWork?(blockId: string | null): void;
	/** What the work pane is showing, so its caption reads as open. */
	workOpen?: string | null | undefined;
	/** Opens Settings › Providers, from a card saying no provider is connected. */
	onProviders?(): void;
	/** Stop on the status pill while a turn runs, for a thread with no message box of its own. */
	onStop?(): void;
	/**
	 * Where the mark goes when the conversation carries it (its status pill,
	 * in the row above the message box): the activity and whether it is going
	 * to sleep, or null. Given, the transcript draws no pill of its own.
	 */
	onMark?: ((mark: WorkMark | null) => void) | undefined;
	/** Older lines are on the desk, above what is loaded. */
	more?: boolean;
	/** Loads them: a page, or back as far as one line. */
	onEarlier?(through?: string): Promise<void>;
}) {
	const scroller = useRef<HTMLDivElement>(null);
	/* Following the conversation is the default and stays true until you
	 * scroll away from the bottom yourself. */
	const pinned = useRef(true);
	/* The scroll the code is about to cause by pinning, so the scrollbar does
	 * not show itself for a move you did not make. */
	const pinning = useRef(false);
	/* The same fact, for the button that offers the way back down. */
	const [following, setFollowing] = useState(true);
	const empty = events.length === 0 && !live;
	/* Pressing the mark opens the work behind it for this turn. It closes
	 * again when the reply lands: what you asked to watch was the turn, not
	 * the transcript. */
	const [workShown, setWorkShown] = useState(false);
	useEffect(() => {
		if (!live) setWorkShown(false);
	}, [live]);
	/* A reply quote is the same jump as a search hit, asked for from inside
	 * the transcript rather than from the search. The later `at` wins. */
	const [jumped, setJumped] = useState<{ eventId: string; at: number } | null>(null);
	const landing = jumped !== null && (focus === null || jumped.at > focus.at) ? jumped : focus;

	/* Everything derived from the written events is worked out once per
	 * change to them, not once per streamed word: a reply streams into a
	 * chapter that can hold hundreds of rows, and only its own bubble moves. */
	const said = useMemo(() => {
		const lines = new Map<string, Quote>();
		for (const event of events) {
			const line = quotedLine(event);
			if (line !== undefined) lines.set(event.id, { who: event.kind === "agent" ? name : "You", said: line });
		}
		return lines;
	}, [events, name]);
	const answered = useMemo(() => superseded(events), [events]);
	/* Who the person looped in here: their answers are said whole, under their faces. */
	const looped = useMemo(() => new Set(events.flatMap((event) => (event.kind === "aside" && event.loopedIn === true ? [event.to] : []))), [events]);
	const reacted = useMemo(() => foldReactions(events), [events]);
	const written = useMemo(() => toBlocks(heardOnce(events, false), false, thread === undefined), [events, thread]);
	/* The items this teammate sent or sorted, live from its own inbox: watched only once the tape has one. */
	const sendsMail = useMemo(
		() =>
			events.some(
				(event) =>
					event.kind === "inbox_sent" ||
					event.kind === "inbox_sorted" ||
					(event.kind === "user" && event.aboutItem !== undefined) ||
					(event.kind === "link" && event.openerId !== undefined) ||
					// A quiet turn may be an item's: the chapter it opened says whose (tapeRows.ts, `chapterOrigins`).
					(event.kind === "turn" && event.quiet === true) ||
					// A reply or a file is the teammate's own words: only a card names the message behind it.
					(event.kind !== "agent" && "fromItem" in event && event.fromItem !== undefined),
			),
		[events],
	);
	const inboxView = useInbox(sendsMail ? personaId : undefined);
	const inboxRows = useMemo(() => {
		const items = itemsOf(inboxView);
		return { items, work: inboxWork(items), onOpen: onOpenInboxItem };
	}, [inboxView, onOpenInboxItem]);
	const onJump = useCallback((eventId: string) => setJumped({ eventId, at: Date.now() }), []);
	/* A row is skipped while its props are the same, so the thread it is
	 * handed is made once, not once per render. */
	const rowThread = useMemo(() => thread ?? dmOf(personaId), [thread, personaId]);
	/* One retry per notice for as long as the events are these; a fresh
	 * function each render would wake the row it is given to. */
	const retries = useMemo(() => {
		const made = new Map<string, (() => void) | undefined>();
		return (noticeId: string) => {
			if (!made.has(noticeId) && onRetryMessage !== undefined) made.set(noticeId, retryForNotice(events, noticeId, onRetryMessage));
			return made.get(noticeId);
		};
	}, [events, onRetryMessage]);

	/* The teammate's own conversation can run its failed turn again; a thread's cannot. */
	const runAgain = useCallback(() => wire.command("session.retry", { personaId }), [personaId]);

	/* A flight on its way: a jump to a row, or back down to the latest line (transcript/hooks.ts). */
	const flying = useRef<(() => void) | null>(null);
	/* Takes in where the scroll is, as after a scroll: what a flight calls when it has arrived. */
	const read = useRef(() => {});
	/* Puts the rows near the view in the page (useRowWindow, below), for the scroll to call. */
	const moveRef = useRef(() => {});

	/* The window opens on the tape's last lines. Nearing the top loads the
	 * page above, and the rows you were reading stay where they were: the
	 * column grows upward by exactly what arrived. */
	const earlierRef = useRef<{ more: boolean; load?: ((through?: string) => Promise<void>) | undefined }>({ more });
	earlierRef.current = { more, load: onEarlier };
	const anchor = useRef<{ row: HTMLElement | null; at: number; first: string | undefined } | null>(null);
	const firstShown = useRef(events[0]?.id);
	firstShown.current = events[0]?.id;
	const loadEarlier = useCallback((through?: string) => {
		const { more, load } = earlierRef.current;
		const el = scroller.current;
		if (!more || load === undefined || !el || anchor.current !== null) return;
		// The top row as it stands now: when the page lands above it, the
		// scroll moves by however far it was pushed down, and by nothing
		// else, so a scroll made while the page was on its way is kept.
		const row = el.querySelector<HTMLElement>(".tape-column > .tape-row");
		const taken = { row, at: row === null ? 0 : placeOf(el, row), first: firstShown.current };
		anchor.current = taken;
		el.dataset["landing"] = "";
		void load(through).finally(() => {
			// The page lands as a render that may not have committed when the
			// load settles; a frame later it has, and the layout effect below
			// has let go of the anchor. One still held means nothing arrived:
			// let the next scroll ask again.
			requestAnimationFrame(() => {
				if (anchor.current === taken) anchor.current = null;
				if (anchor.current === null) delete el.dataset["landing"];
			});
		});
	}, []);
	useLayoutEffect(() => {
		const el = scroller.current;
		const was = anchor.current;
		if (!el || was === null || events[0]?.id === was.first) return;
		anchor.current = null;
		if (pinned.current || was.row === null || !was.row.isConnected) {
			delete el.dataset["landing"];
			return;
		}
		const pushed = placeOf(el, was.row) - was.at;
		if (pushed !== 0) {
			el.scrollTop += pushed;
			pinning.current = true;
		}
		// The page in place, the engine anchors the view again.
		delete el.dataset["landing"];
	}, [events]);
	// A search hit or a quoted reply above the window: load back to it, and
	// the jump lands once it is there.
	useEffect(() => {
		if (landing === null || !more || events.some((one) => one.id === landing.eventId)) return;
		loadEarlier(landing.eventId);
	}, [landing, more, events, loadEarlier]);
	const loadEarlierRef = useRef(loadEarlier);
	loadEarlierRef.current = loadEarlier;

	// biome-ignore lint/correctness/useExhaustiveDependencies: the scroller mounts and unmounts with empty, and the listeners move with it.
	useEffect(() => {
		const el = scroller.current;
		if (!el) return;
		// The layout the last decision was taken on. A scroll event lands a
		// frame after the scroll that caused it, and while the window is being
		// resized every frame reflows the bubbles: the pin's own scroll arrives
		// to a column hundreds of pixels taller or shorter than the one it
		// pinned, and read as distance it looks like you scrolling away. So a
		// scroll that comes with a new layout never lets go of the bottom; only
		// one on the layout already seen can, or one the person made: after a
		// chapter opens, the rows drawn in the background change the column's
		// height nearly every frame, and a flick up read as the pin's own
		// scroll was thrown back to the bottom.
		let seen = { height: el.scrollHeight, view: el.clientHeight };
		let reached = Number.NEGATIVE_INFINITY;
		const reach = () => {
			reached = performance.now();
		};
		const onPointer = (event: PointerEvent) => {
			// On the scroller itself, not a row in it: its scrollbar.
			if (event.target === el) reach();
		};
		// The thumb the scroller draws for itself (ui/Scroll.tsx), pressed or
		// dragged, and a press on its track: the person's scroll as much as a
		// wheel is. A drag up from the foot passes rows whose heights are
		// still being learned, a new layout nearly every frame, and read as
		// the pin's own scroll it would be thrown back to the bottom.
		const bar = el.parentElement;
		const onBar = (event: PointerEvent) => {
			if (event.buttons !== 0 && (event.target as Element).closest(".scroll-track") !== null) reach();
		};
		const onKey = (event: KeyboardEvent) => {
			if (SCROLL_KEYS.has(event.key)) reach();
		};
		const measure = () => {
			const changed = el.scrollHeight !== seen.height || el.clientHeight !== seen.view;
			if (pinned.current && changed && performance.now() - reached > REACH_MS) {
				pin();
				return;
			}
			seen = { height: el.scrollHeight, view: el.clientHeight };
			// A flight was sent where it is going: passing the bottom's slack on
			// its way neither takes up following nor lets go of it. The way
			// back down is offered by where the view is, as ever.
			const near = el.scrollHeight - el.scrollTop - el.clientHeight < PIN_SLACK;
			if (flying.current === null) pinned.current = near;
			setFollowing(near);
			if (el.scrollTop < EARLIER_SLACK) loadEarlierRef.current();
		};
		const pin = () => {
			seen = { height: el.scrollHeight, view: el.clientHeight };
			// Nor under a flight: a write would end it where it stood.
			if (!pinned.current || flying.current !== null) return;
			// Never under the person's own scroll: a write there, even one to
			// where it already is, cuts their flick short. Their scroll is read
			// on its frame and either lets go of the bottom or pins again.
			if (performance.now() - reached <= REACH_MS) return;
			const was = el.scrollTop;
			el.scrollTop = el.scrollHeight;
			// Only a scroll that really moves fires an event to be told apart.
			if (el.scrollTop !== was) pinning.current = true;
		};
		// A scroll, a reflow and a resize can all land in one frame, and each
		// would read the layout and write the position again; they are done
		// once, on the frame.
		let frame = 0;
		let scrolled = false;
		let resized = false;
		const settle = () => {
			frame = 0;
			// A scroll the person made is read before a reflow pins, since it
			// may have let go of the bottom.
			if (scrolled && performance.now() - reached <= REACH_MS) {
				scrolled = false;
				measure();
			}
			if (resized) pin();
			if (scrolled) measure();
			scrolled = false;
			resized = false;
			moveRef.current();
		};
		const ask = () => {
			if (frame === 0) frame = requestAnimationFrame(settle);
		};
		const onScroll = () => {
			scrolled = true;
			ask();
		};
		read.current = onScroll;
		const onResize = () => {
			resized = true;
			ask();
		};
		el.addEventListener("scroll", onScroll, { passive: true });
		el.addEventListener("wheel", reach, { passive: true });
		el.addEventListener("touchmove", reach, { passive: true });
		el.addEventListener("pointerdown", onPointer, { passive: true });
		bar?.addEventListener("pointerdown", onBar, { passive: true });
		bar?.addEventListener("pointermove", onBar, { passive: true });
		el.addEventListener("keydown", onKey);
		// Markdown lays out after the event lands, so the column's height
		// changes without a scroll event; this is what notices.
		const observer = new ResizeObserver(onResize);
		observer.observe(el);
		if (el.firstElementChild) observer.observe(el.firstElementChild);
		// A row swapped for another is a new layout too, even when the column
		// ends the height it was. The line you send is a stand-in until the
		// core writes it, then a row of its own in the same place: WebKit
		// moves the scroll up by the row it took out, and the new row, drawn
		// at its own height at once (above), leaves the column as tall as
		// before, so nothing resizes. That scroll, on a layout already seen,
		// would read as you scrolling away and leave the line under the
		// composer.
		const rows = new window.MutationObserver(onResize);
		if (el.firstElementChild) rows.observe(el.firstElementChild, { childList: true });
		pin();
		return () => {
			el.removeEventListener("scroll", onScroll);
			el.removeEventListener("wheel", reach);
			el.removeEventListener("touchmove", reach);
			el.removeEventListener("pointerdown", onPointer);
			bar?.removeEventListener("pointerdown", onBar);
			bar?.removeEventListener("pointermove", onBar);
			el.removeEventListener("keydown", onKey);
			observer.disconnect();
			rows.disconnect();
			cancelAnimationFrame(frame);
			read.current = () => {};
		};
		// The scroll listener above is enough while the events are the same.
	}, [empty]);

	// Hooks before the empty-state return, so their order never changes.
	const arrived = useMemo(() => withStreaming(written, streaming), [written, streaming]);
	const hidden = useCadence(personaId, arrived);
	const queued = hidden.size > 0;
	// The mark moves by the tape and says the row's words.
	const currentActivity = useMemo(
		() => (live || queued ? activityOf(events, streaming, queued, words) : words !== undefined ? { phase: "rest" as const, word: words } : null),
		[live, queued, events, streaming, words],
	);
	const { activity, sleeping } = useSleep(personaId, useLanding(personaId, useSteady(currentActivity)));
	const mark: WorkMark | null = activity !== null ? { activity, sleeping } : null;
	/* The mark is handed up when what it says changes, not each time it is
	 * worked out, which is for every line and every streamed bubble: each
	 * handing up is a second render, of the conversation around this one,
	 * asked for from inside the first, and a long reply's worth of those in
	 * a row trips React's guard against an update that never ends. */
	const markSaid = JSON.stringify(mark);
	// biome-ignore lint/correctness/useExhaustiveDependencies: `markSaid` is the mark, by what it says.
	useEffect(() => {
		onMark?.(mark);
	}, [onMark, markSaid]);

	// A thread is said once: as its answer when one came back, else as its
	// marker. Your own answer to a card is on the card, so it draws no row.
	// A helper or a command has no row: it is in the path of the turn that
	// started it (toBlocks), and one another thread started is in the
	// Threads list, as every one is.
	// A job that fired again and again with nothing drawn between is one row,
	// so this is decided on what is left to draw.
	// A block that holds what it held is the block it was (keepBlocks), so
	// its row is handed what it was handed before and is not drawn again.
	// In the teammate's own conversation a turn that said nothing in the chat
	// draws nothing (withoutUnsaidTurns): what it read and sent is on the line
	// under a reply, never a line of its own.
	// A turn the agent refused is one line saying why, and refusals one
	// after another for one reason are one line that counts them (foldRefusals).
	const drawnBefore = useRef<Block[]>([]);
	const blocks = useMemo(() => {
		const grouped = groupSent(groupCalls(groupScheduled(groupInbox(
			arrived.filter(
				(block) =>
					!(
						block.kind === "event" &&
						(hidden.has(block.event.id) ||
							answered.has(block.event.id) ||
							reacted.lines.has(block.event.id) ||
							(block.event.kind === "delivery" && block.event.cause.kind === "answer") ||
							isRunLink(block.event) ||
							// Work taking an inbox item started is a work thread with a row of its own, not a handoff.
							(onOpenThreads !== undefined && block.event.kind === "link" && handedIn(block.event, personaId) && !inboxRows.work.has(block.event.thread)))
					),
			),
		))));
		const drawn = keepBlocks(drawnBefore.current, foldRefusals(thread !== undefined ? grouped : withoutUnsaidTurns(grouped, inboxRows.work)));
		drawnBefore.current = drawn;
		return drawn;
	}, [arrived, hidden, answered, reacted, onOpenThreads, personaId, inboxRows.work, thread]);
	/* What started each chapter the person did not, from the tape and the teammate's inbox. */
	const origins = useMemo(() => chapterOrigins(events, inboxRows.items, personaId), [events, inboxRows.items, personaId]);
	/* What woke each quiet turn the inbox started, in the teammate's own
	 * conversation, by the run of steps whose line says it (Steps): a
	 * chapter's first turn says it there rather than under the chapter, so
	 * the event reads one way. */
	const woke = useMemo(
		() => (thread === undefined ? stepsOrigins(written, turnOrigins(events, inboxRows.items, personaId, origins)) : new Map<string, TurnOrigin>()),
		[thread, written, events, inboxRows.items, personaId, origins],
	);
	// A running turn's steps are the composer's to show, and the pane's; its
	// caption comes once the turn has ended. Of the rest, only a block that
	// draws something is a row: a time is drawn over a row, never over one
	// that draws nothing, and a chapter with nothing in it is drawn only
	// when it is the latest or says what started it (tapeRows.ts, layRows).
	const laid = useMemo(
		() => layRows(blocks.filter((block) => !(block.kind === "steps" && block.open === true && live && onOpenWork !== undefined)), origins),
		[blocks, live, onOpenWork, origins],
	);
	/* The chapters whose first turn's line is drawn, and says what started them. */
	const saidOnTurn = useMemo(() => new Set(laid.blocks.flatMap((block) => (block.kind === "steps" ? (woke.get(block.id)?.chapter ?? []) : []))), [laid, woke]);
	const underway = useMemo(
		() =>
			onOpenThreads === undefined
				? { count: 0, from: [] }
				: handoffsUnderway(events.filter((event) => !(event.kind === "link" && inboxRows.work.has(event.thread))), personaId, workingSides ?? []),
		[onOpenThreads, events, personaId, workingSides, inboxRows.work],
	);
	// Which side each block speaks from, with the machinery between two
	// messages transparent, so two agent lines around a tool call are still
	// one run of speech.
	const sides = useMemo(() => laid.blocks.map(sideOf), [laid]);
	const sideBefore = (index: number): Side => {
		for (let at = index - 1; at >= 0; at--) if (sides[at] !== null) return sides[at]!;
		return null;
	};
	const sideAfter = (index: number): Side => {
		for (let at = index + 1; at < sides.length; at++) if (sides[at] !== null) return sides[at]!;
		return null;
	};

	const rows = useMemo(() => laid.blocks.map((block, index) => ({ block, index, id: blockId(block) })), [laid]);
	const ids = useMemo(() => rows.map((row) => row.id), [rows]);
	// A file message inside a run of them is found by the run's row, and a
	// step, an outcome or a helper by the line under its turn's reply.
	const jump = useMemo(() => {
		if (landing === null) return undefined;
		const holds = (block: Block): boolean =>
			(block.kind === "sent" && block.messages.some((message) => message.id === landing.eventId)) ||
			(block.kind === "steps" && block.items.some((item) => item.id === landing.eventId)) ||
			(block.kind === "inbox" && block.sent.some((one) => one.id === landing.eventId));
		const found = rows.find((row) => holds(row.block))?.id;
		if (found !== undefined || ids.includes(landing.eventId)) return found ?? landing.eventId;
		// A chapter left out for having nothing drawn lands on the next row that is.
		const at = events.findIndex((event) => event.id === landing.eventId);
		if (at >= 0) {
			const shown = new Set(ids);
			for (let next = at + 1; next < events.length; next++) if (shown.has(events[next]!.id)) return events[next]!.id;
		}
		return landing.eventId;
	}, [landing, rows, ids, events]);
	// Made once per jump: a new one each render would send the flight again.
	const flight = useMemo(() => (landing === null || jump === undefined ? landing : { eventId: jump, at: landing.at }), [landing, jump]);
	useScrollToEvent(scroller, pinned, flying, read, flight, events);
	const { heights, isDrawn, probed, move, touch } = useRowWindow({ scroller, pinned, pinning, flying, anchor, thread: `${rowThread.kind}:${rowThread.key}`, ids, arrived: written, jump });
	moveRef.current = move;
	// While a page of older lines is on its way, the row it is measured
	// against is read again after every render, so what a window move or a
	// height learned did to its place is not taken for the page's doing.
	useLayoutEffect(() => {
		const el = scroller.current;
		const taken = anchor.current;
		if (el && taken?.row?.isConnected) taken.at = placeOf(el, taken.row);
	});

	if (empty) {
		if (opener) return <div className="flex-1" />;
		return (
			<div className="flex flex-1 flex-col items-center justify-center gap-3 px-6 pb-16">
				<Avatar id={personaId} name={name} size={48} hash={avatarHash} />
				<p className="text-lg font-semibold">{name}</p>
				<p className="max-w-[360px] text-center text-md text-ink-2">{goal?.trim() ? goal.trim() : "Nothing said yet. Say hello below."}</p>
			</div>
		);
	}

	/** One row of the column. `probe` is the same row drawn off to the side to be measured. */
	const rowOf = ({ block, index, id }: (typeof rows)[number], probe: boolean) => {
		const stamp = laid.stamped.has(id);
		const event = block.kind === "event" ? block.event : null;
		const side = sides[index] ?? null;
		const run: Run = {
			top: side !== null && !stamp && sideBefore(index) === side,
			bottom: side !== null && sideAfter(index) === side,
		};
		return (
			<div key={probe ? `probe:${id}` : id} {...(probe ? { "data-probe": id } : { "data-event-id": id })} data-members={block.kind === "sent" ? block.messages.map((message) => message.id).join(" ") : undefined} className="tape-row">
				{stamp && <p className="rule-line rule-line-plain tape-stamp">{stampText(tsOf(block))}</p>}
				{block.kind === "refusal" ? (
					<RefusalLine refusal={block} />
				) : block.kind === "scheduled" ? (
					<ScheduledGroup name={block.name} runs={block.runs} />
				) : block.kind === "inbox" ? (
					<InboxSentRow title={block.title} sent={block.sent} people={people} />
				) : block.kind === "calls" ? (
					<CallGroup calls={block.calls} personaId={personaId} people={people} onOpen={(link) => onOpenThread?.({ thread: threadOfLink(link), title: link.title })} />
				) : block.kind === "steps" ? (
					<Steps
						id={block.id}
						items={block.items}
						{...(block.elapsed !== undefined ? { elapsed: block.elapsed } : {})}
						// A turn open only for its helpers is not over: no line under it until it is (the mark below is the line).
						live={(live || waiting) && block.open === true}
						shown={workShown}
						people={people}
						origin={woke.get(block.id)?.items}
						{...(onOpenWork !== undefined ? { onOpenWork, open: workOpen === block.id } : {})}
					/>
				) : block.kind === "sent" ? (
					<Row
						personaId={personaId}
						thread={rowThread}
						ownerName={name}
						event={block.messages[block.messages.length - 1]!}
						files={block.files}
						working={false}
						loopedIn={false}
						quote={undefined}
						top={run.top}
						bottom={run.bottom}
						people={people}
						// None, as a line with no reactions has none: an empty list made here would be a new one each render, and the row drawn again for it.
						reactions={block.messages.some((message) => reacted.on.has(message.id)) ? block.messages.flatMap((message) => reacted.on.get(message.id) ?? []) : undefined}
						{...(onReply !== undefined ? { onReply } : {})}
						{...(onReact !== undefined ? { onReact } : {})}
						{...(onOpenThread !== undefined ? { onOpenThread } : {})}
						onJump={onJump}
					/>
				) : event === null || event.kind === "outcome" || event.kind === "inbox_sent" || event.kind === "inbox_sorted" ? null : (
					<Row
						personaId={personaId}
						thread={rowThread}
						ownerName={name}
						event={event}
						working={
							event.kind === "link" &&
							((event.threadKind === "call" && (workingCalls?.includes(event.thread) ?? false)) || (event.threadKind === "side" && (workingSides?.includes(event.thread) ?? false)))
						}
						loopedIn={event.kind === "delivery" && event.cause.kind === "peer" && looped.has(event.cause.personaId)}
						quote={event.kind === "user" && event.replyTo !== undefined ? said.get(event.replyTo) : undefined}
						top={run.top}
						bottom={run.bottom}
						people={people}
						{...(onRetryMessage && event.kind === "notice" ? { onRetry: retries(event.id) } : {})}
						{...(thread === undefined && !readOnly && event.kind === "notice" && failedLast(events, event.id) ? { onRunAgain: runAgain } : {})}
						readOnly={readOnly}
						reactions={reacted.on.get(event.id)}
						{...(onReply !== undefined ? { onReply } : {})}
						{...(onReact !== undefined ? { onReact } : {})}
						{...(onOpenThread !== undefined ? { onOpenThread } : {})}
						{...(onOpenScreen !== undefined ? { onOpenScreen } : {})}
						{...(onProviders !== undefined ? { onProviders } : {})}
						onJump={onJump}
					/>
				)}
				{isChapter(block) && origins.has(id) && !saidOnTurn.has(id) && <ChapterOrigin itemIds={origins.get(id)!} people={people} />}
			</div>
		);
	};
	// A run of rows not in the page is one gap, as tall as they are.
	const drawnRows: ReactNode[] = [];
	let gap = 0;
	let gapFrom: string | null = null;
	const closeGap = () => {
		if (gapFrom !== null) drawnRows.push(<div key={`gap:${gapFrom}`} className="tape-gap" style={{ height: gap }} />);
		gap = 0;
		gapFrom = null;
	};
	const measured: ReactNode[] = [];
	// How tall the rows stand in all, by what is known of them: the column
	// holds at least this much room (index.css, .tape-room).
	let whole = 0;
	rows.forEach((row, at) => {
		if (isDrawn(at, row.id)) {
			closeGap();
			drawnRows.push(rowOf(row, false));
			// One drawn for the first time counts once it has been measured.
			whole += heights.known.get(row.id) ?? 0;
			return;
		}
		gapFrom ??= row.id;
		gap += heightOf(heights, row.id);
		whole += heightOf(heights, row.id);
		if (probed.includes(row.id)) measured.push(rowOf(row, true));
	});
	closeGap();

	return (
		<div className="relative flex min-h-0 flex-1 flex-col">
		<InboxRows.Provider value={inboxRows}>
		<Scroll scrollerRef={scroller} programmatic={pinning}>
			{/* `justify-end` rests a short conversation on the composer rather
			    than stranding it at the top of an empty pane. In a thread the
			    room at the bottom is the status pill's for as long as it is
			    there — through the landing and the sleep, not just the turn — so
			    the last bubble never slides under it; it opens and closes at
			    once, since easing it would reflow every row for the length of
			    the ease. The conversation holds its pill's row under the
			    scroller instead (Conversation.tsx), whether or not it shows. */}
			{/* A row pressed or typed in is noted here, so it stays in the page. */}
			<div
				className={`tape-column mx-auto flex min-h-full w-full max-w-[46rem] flex-col justify-end px-6 pt-6 ${activity !== null && onMark === undefined ? "pb-14" : "pb-6"}`}
				onClickCapture={touch}
				onInputCapture={touch}
			>
				{/* Scrolling up loads these on its own; the key is for a window
				    whose loaded lines are too short to scroll. */}
				{more && onEarlier !== undefined && (
					<button type="button" className="control btn btn-sm mb-3 self-center" onClick={() => loadEarlier()}>
						Earlier messages
					</button>
				)}
				{drawnRows}
				{underway.count > 0 && (
					<button type="button" className="rule-line rule-line-plain mt-3 w-full" onClick={onOpenThreads}>
						<span className="min-w-0 truncate">
							Working on {underway.count === 1 ? "a handoff" : `${underway.count} handoffs`} from {namesSaid(underway.from)}
						</span>
						<span className="shrink-0">· Open</span>
					</button>
				)}
				{measured.length > 0 && (
					<div className="tape-probe" aria-hidden="true">
						{measured}
					</div>
				)}
				<div className="tape-room" style={{ height: whole }} />
			</div>
		</Scroll>
		</InboxRows.Provider>
		{activity !== null && onMark === undefined && (
			<div className="ambient">
				<div className="mx-auto w-full max-w-[46rem] px-6">
					<StatusPill
						activity={activity}
						sleeping={sleeping}
						open={onOpenWork !== undefined ? workOpen === null : workShown}
						title={(onOpenWork !== undefined ? workOpen === null : workShown) ? "Hide the work" : "Show the work"}
						onToggle={() => (onOpenWork !== undefined ? onOpenWork(null) : setWorkShown((was) => !was))}
						onStop={onStop}
					/>
				</div>
			</div>
		)}
		{!following && (
			<button
				type="button"
				className="control btn send jump-latest absolute right-8 bottom-3"
				title="Jump to the latest"
				aria-label="Jump to the latest"
				onClick={() => {
					const el = scroller.current;
					if (!el) return;
					pinned.current = true;
					fly(
						el,
						flying,
						() => el.scrollTo({ top: el.scrollHeight, behavior: "smooth" }),
						() => {
							el.scrollTop = el.scrollHeight;
							read.current();
						},
					);
				}}
			>
				<ArrowDownIcon />
			</button>
		)}
		</div>
	);
}

/**
 * One written row. Memoized: while a reply streams, every row above it gets
 * the same props and is skipped, so the cost of a word is the live bubble's.
 */
const Row = memo(function Row({
	personaId,
	thread,
	ownerName,
	event,
	working,
	loopedIn,
	quote,
	top,
	bottom,
	people,
	reactions,
	files,
	onReply,
	onReact,
	onRetry,
	onRunAgain,
	onOpenThread,
	onOpenScreen,
	onProviders,
	onJump,
	readOnly = false,
}: {
	/** No card here can be answered: one still waiting is its resting line. */
	readOnly?: boolean;
	personaId: string;
	thread: ThreadId;
	/** Whose tape this is: the teammate, so a card can speak of it in the third person. */
	ownerName: string;
	event: Exclude<TranscriptEvent, Step>;
	working: boolean;
	/** A delivery from a colleague the person looped into this thread: its one answer. */
	loopedIn: boolean;
	/** What the message this one replies to said, when it is on the tape. */
	quote: Quote | undefined;
	top: boolean;
	bottom: boolean;
	people: ReadonlyMap<string, Person> | undefined;
	/** Emoji the phone or this window sent as lines of their own, folded onto this one: yours. */
	reactions: string[] | undefined;
	/** A turn's files sent a message each, drawn as one with this, the newest, as their line. */
	files?: SentItem[] | undefined;
	onRetry?: (() => void) | undefined;
	/** Runs the failed turn this notice reports again (`session.retry`). */
	onRunAgain?: (() => Promise<unknown>) | undefined;
	onReply?(target: ReplyTarget): void;
	onReact?(target: ReactTarget, emoji: string): void;
	onOpenThread?(thread: ThreadRef): void;
	onOpenScreen?(): void;
	onProviders?(): void;
	onJump(eventId: string): void;
}) {
	const run: Run = { top, bottom };
	const worn = { theirs: event.kind === "user" || event.kind === "agent" ? event.reactions : undefined, yours: reactions };
	const who = { id: personaId, name: ownerName, hash: people?.get(personaId)?.hash };
	// Every kind of card that waits is caught here, ahead of its own drawing, so none keeps a key.
	if (readOnly && waits(event, Date.now())) return <SettledAsk state="Not answered" what={askLine(event, ownerName)} who={ownerName} />;
	if ((event.kind === "permission" || event.kind === "human_action" || event.kind === "passkey_ask" || event.kind === "credential_ask") && event.from?.kind === "call") {
		const origin = event.from;
		return (
			<div>
				<button type="button" className="said-name"
					onClick={() => onOpenThread?.({ thread: { kind: "call", key: origin.thread }, ...(origin.title ? { title: origin.title } : {}) })}>
					From the call{origin.title ? ` · ${origin.title}` : ""}
				</button>
				{event.kind === "permission" && <Permission thread={thread} event={event} who={who} />}
				{event.kind === "human_action" && <HumanAction thread={thread} event={event} who={who} {...(onOpenScreen !== undefined ? { onOpenScreen } : {})} />}
				{event.kind === "credential_ask" && <CredentialAsk event={event} teammate={ownerName} />}
				{event.kind === "passkey_ask" && <PasskeyAskCard personaId={personaId} event={event} teammate={ownerName} />}
			</div>
		);
	}
	switch (event.kind) {
		case "user":
			return event.scheduled !== undefined ? (
				<ScheduledLine name={event.scheduled.name} prompt={event.text} />
			) : (
				<UserBubble personaId={personaId} event={event} quote={quote} people={people} run={run} reactions={worn} onJump={onJump} {...(onReply !== undefined ? { onReply } : {})} />
			);

		case "agent":
			return (
				<AgentSay
                    {...(onOpenThread !== undefined ? { onOpenThread } : {})}
					personaId={personaId}
					event={event}
					files={files}
					run={run}
					reactions={worn}
					bubble={people?.get(personaId)?.bubble}
					{...(onReply !== undefined ? { onReply } : {})}
					{...(onReact !== undefined ? { onReact } : {})}
				/>
			);

		/* Where the turn stopped. Drawn only when the stop was not the agent's
		 * own choice; a count of tokens is the harness's business, not the
		 * conversation's. */
		case "turn":
			if (event.stopReason === "end_turn") return null;
			return <p className="instrument mt-1 text-right text-ink-4">{event.stopReason.replace(/_/g, " ")}</p>;

		case "notice":
			if (event.level === "error")
				return (
					<ErrorCard
						text={event.text}
						personaId={personaId}
						{...(onRetry ? { onRetry } : {})}
						{...(onRunAgain ? { onRunAgain } : {})}
						{...(onProviders ? { onProviders } : {})}
					/>
				);
			return (
				<p
					className="rule-line rule-line-plain gap-1.5"
					style={{ color: event.level === "info" ? "var(--ink-3)" : event.level === "warn" ? "var(--warn)" : "var(--danger)" }}
				>
					{event.level !== "info" && <WarningIcon className="shrink-0" />}
					<span className="selectable font-normal">{event.text}</span>
				</p>
			);

		/* Where the agent's working context reset: a line across the column
		 * with the chapter's name on it once it has one. The close arrives as
		 * one superseded marker, so there is no interim state to draw. */
		case "chapter":
			return (
				<p className="chapter-rule">
					<span className="chapter-pill">
						<span className="line-label chapter-label">Chapter</span>
						<b className="chapter-title">{event.title !== undefined && event.title !== "" ? event.title : "New chapter"}</b>
						<span className="chapter-when">· {stampText(event.ts)}</span>
					</span>
				</p>
			);

		case "permission":
			return (
				<Prompted itemId={event.fromItem} people={people}>
					<Permission thread={thread} event={event} who={who} />
				</Prompted>
			);

		case "plan":
			return <Plan entries={event.entries} />;

		case "human_action":
			return (
				<Prompted itemId={event.fromItem} people={people}>
					<HumanAction thread={thread} event={event} who={who} {...(onOpenScreen !== undefined ? { onOpenScreen } : {})} />
				</Prompted>
			);

		case "credential_ask":
			return (
				<Prompted itemId={event.fromItem} people={people}>
					<CredentialAsk event={event} teammate={ownerName} />
				</Prompted>
			);

		case "cookie_ask":
			return (
				<Prompted itemId={event.fromItem} people={people}>
					<CookieAskCard event={event} personaId={personaId} teammate={ownerName} onOpenScreen={onOpenScreen} />
				</Prompted>
			);

		/* A share record: the cookies the person shared, listed and removed
		 * in the teammate's pane. The ask that led to it is the line here. */
		case "cookie_offer":
			return null;
		case "secret_use_ask":
			return <SecretUseAsk event={event} teammate={ownerName} />;

		case "passkey_ask":
			return <PasskeyAskCard personaId={personaId} event={event} teammate={ownerName} />;

		/* The pair's exchange hit its cap: a live card while it waits on the
		 * person, a quiet rule line once it is settled either way. */
		case "exchange_paused":
			return <ExchangePaused personaId={personaId} ownerName={ownerName} event={event} />;

		/* The teammate passed its hourly limit on quiet turns: the same card,
		 * for one teammate. */
		case "quiet_paused":
			return <QuietPaused personaId={personaId} ownerName={ownerName} event={event} />;

		/* A thread with a colleague while it has no answer to show: hung
		 * under the row before it, the way a reply's steps are, so the
		 * conversation reads the same either side of the answer arriving.
		 * Pressing it opens the thread in the inspector's place. */
		case "peer":
			return (
				<button type="button" className="hung-line" data-missed={event.status === "failed" || undefined} onClick={() => onOpenThread?.({ thread: { kind: "pair", key: event.threadKey }, withName: event.withName })}>
					<Avatar id={event.withPersonaId} name={event.withName} size={16} hash={people?.get(event.withPersonaId)?.hash} />
					<span className="min-w-0 truncate">{peerLine(event)}</span>
					<ChevronRightIcon />
				</button>
			);

		/* A colleague's answer or handoff, in their voice: their face, their
		 * name and the start of what they said, hung under the row before
		 * it. A result from a work thread opens that thread; any other opens
		 * the pair's, with the handoff's request and reply route. Your own
		 * answer never gets here: it is on its card. */
		case "delivery": {
			const cause = event.cause;
			const line = deliveryLine(event, ownerName);
			if (cause.kind === "answer" || line === null) return null;
			if (loopedIn && cause.kind === "peer") return <AnswerUnderFace cause={cause} text={event.text} ts={event.ts} people={people} />;
			return (
				<button
					type="button"
					className="hung-line"
					data-missed={deliveryMissed(event) || undefined}
					onClick={() => onOpenThread?.(event.from?.kind === "side" ? {
						thread: { kind: "side", key: event.from.thread },
						...(cause.about !== "" ? { title: cause.about } : {}),
					} : {
						thread: { kind: "pair", key: cause.threadKey },
						withName: cause.name,
						...(cause.kind === "handoff" ? { handoff: cause } : {}),
					})}
				>
					<Avatar id={cause.personaId} name={line.name} size={16} hash={people?.get(cause.personaId)?.hash} />
					<span className="min-w-0 truncate">
						<span className="hung-line-name">{line.name}</span> {line.said}
					</span>
					<ChevronRightIcon />
				</button>
			);
		}

		/* A thread this conversation holds: a work thread, a pair, a call. One
		 * row that fills in as the thread goes, and opens it in the right-hand
		 * pane. */
		case "link":
			return <ThreadLink link={event} owner={personaId} people={people} working={working} onOpen={() => onOpenThread?.({ thread: threadOfLink(event), title: event.title })} />;

		/* The markers links replaced. The window declares `threads2`, so the
		 * desk sends it a link for each, even for one written long ago. */
		case "side":
		case "subagent":
		case "call":
			return null;

		case "aside":
			return <AsideLine aside={event} personaId={personaId} here={thread} people={people} onOpenThread={onOpenThread} />;

		case "computer_frame":
			return <ComputerFrame personaId={personaId} eventId={event.id} dataUrl={event.dataUrl} whole={event.whole} />;

		/* Older tapes carry a download's progress; it now lives on the
		 * computer's button, and the conversation never shows it. */
		case "computer_pull":
			return null;
	}
});

/** A thread's link row, said as a work thread when taking an inbox item started it (InboxRows' `work`). */
function ThreadLink(props: Omit<Parameters<typeof LinkRow>[0], "inboxWork">) {
	const { work } = useContext(InboxRows);
	return <LinkRow {...props} inboxWork={props.link.threadKind === "side" && work.has(props.link.thread)} />;
}

/** What opens a thread from a line: the thread, and what the line knew about it. */
export type ThreadRef = {
	eventId?: string;
	thread: ThreadId;
	/** What a link called it. */
	title?: string;
	/** The teammate a pair is with. */
	withName?: string;
	handoff?: Extract<DeliveryCause, { kind: "handoff" }>;
};

/**
 * A line nobody typed: a schedule fired. One row naming the job, with the
 * whole prompt behind a press, because debugging a schedule means reading
 * what it actually said.
 */
function ScheduledLine({ name, prompt }: { name: string; prompt: string }) {
	const [open, setOpen] = useState(false);
	return (
		<div className="mt-3 flex flex-col items-end">
			<button type="button" className="step w-auto max-w-[78%]" aria-expanded={open} onClick={() => setOpen((was) => !was)}>
				<ClockIcon className="shrink-0 text-ink-3" />
				<span className="min-w-0 truncate">
					<span className="text-ink-3">Scheduled · </span>
					{name}
				</span>
				{open ? <ChevronDownIcon className="shrink-0 text-ink-3" /> : <ChevronRightIcon className="shrink-0 text-ink-3" />}
			</button>
			{open && <div className="speech said-me mt-1">{prompt}</div>}
		</div>
	);
}

/**
 * A job that fired again and again with nothing said between: one row that
 * counts the runs. Pressed, it lists when each ran, oldest first, and shows
 * the latest prompt, which is the one that is still in force.
 */
function ScheduledGroup({ name, runs }: { name: string; runs: ScheduledEvent[] }) {
	const [open, setOpen] = useState(false);
	const latest = runs[runs.length - 1]!;
	return (
		<div className="mt-3 flex flex-col items-end">
			<button
				type="button"
				className="step w-auto max-w-[78%]"
				aria-label={`Scheduled, ${name}, ran ${runs.length} times`}
				aria-expanded={open}
				onClick={() => setOpen((was) => !was)}
			>
				<ClockIcon className="shrink-0 text-ink-3" />
				<span className="flex min-w-0">
					<span className="shrink-0 text-ink-3">Scheduled · </span>
					<span className="truncate">{name}</span>
					<span className="shrink-0 text-ink-3"> · ran {runs.length} times</span>
				</span>
				{open ? <ChevronDownIcon className="shrink-0 text-ink-3" /> : <ChevronRightIcon className="shrink-0 text-ink-3" />}
			</button>
			{open && (
				<>
					<ul className="instrument mt-1 flex flex-col items-end">
						{runs.map((run) => (
							<li key={run.id}>{runTime(run.ts)}</li>
						))}
					</ul>
					<div className="speech said-me mt-1">{latest.text}</div>
				</>
			)}
		</div>
	);
}

/**
 * Calls one after another with nothing said between: one quiet line that
 * counts them and their time on the line. Pressed, it lists each call's own
 * line, oldest first, each opening that call.
 */
function CallGroup({
	calls,
	personaId,
	people,
	onOpen,
}: {
	calls: CallLink[];
	personaId: string;
	people: ReadonlyMap<string, Person> | undefined;
	onOpen(link: CallLink): void;
}) {
	const [open, setOpen] = useState(false);
	const minutes = Math.round(calls.reduce((sum, link) => sum + ((link.at ?? link.ts) - link.ts), 0) / 60_000);
	const words = `${calls.length} calls · ${minutes < 1 ? "under a minute" : `${minutes} min`} in all`;
	return (
		<div className="flex flex-col">
			<button type="button" className="rule-line rule-line-plain w-full" aria-expanded={open} aria-label={`${words}. ${open ? "Hide" : "Show"} them`} onClick={() => setOpen((was) => !was)}>
				<span className="min-w-0 truncate">{words}</span>
				<span className="shrink-0">· {open ? "Hide" : "Show"}</span>
			</button>
			{open &&
				calls.map((link) => <LinkRow key={link.id} link={link} owner={personaId} people={people} onOpen={() => onOpen(link)} />)}
		</div>
	);
}

const clock = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });

const shortDate = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric" });

const weekday = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric" });

function stampText(at: number): string {
	const when = new Date(at);
	const days = daysBetween(when, new Date());
	if (days === 0) return `Today ${clock.format(when)}`;
	if (days === 1) return `Yesterday ${clock.format(when)}`;
	return `${weekday.format(when)} ${clock.format(when)}`;
}

/** When a run fired: the time, with the date before it when it was not today. */
function runTime(at: number): string {
	const when = new Date(at);
	return daysBetween(when, new Date()) === 0 ? clock.format(when) : `${shortDate.format(when)}, ${clock.format(when)}`;
}

/** Calendar days apart, not elapsed hours: 11pm and 1am are a day apart. */
function daysBetween(then: Date, now: Date): number {
	const midnight = (date: Date) => new Date(date.getFullYear(), date.getMonth(), date.getDate());
	return Math.round((midnight(now).getTime() - midnight(then).getTime()) / 86_400_000);
}
