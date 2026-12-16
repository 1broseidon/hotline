import { useCallback, useEffect, useMemo, useSyncExternalStore } from "react";
import type { Attachment, StreamDelta, ThreadAnswer, ThreadId, ThreadSummary, TranscriptEvent } from "./generated/contract";
import { wholeBubbles } from "./reveal";
import { bubbleId, pacedLive } from "./pacing";
import { activeDeskId, wireFor } from "./desks";
import type { Connection, Target, Wire } from "./wire";

/**
 * Text arriving as the agent writes it, before the message it belongs to has
 * been written down. Keyed by the id the real event will carry, which is how
 * the in-progress bubble knows when it has been superseded.
 */
export type Streaming = {
	messageId: string;
	kind: "agent" | "thought";
	text: string;
	/** First arrival, kept while the live line grows and settles. */
	ts: number;
	/**
	 * The rest of a streamed reply whose first bubbles the desk has already
	 * written: it draws as bubbles `index`, `index + 1`, … of `base` until
	 * their durable twins land, so the screen never loses them in between.
	 */
	bubbleOf?: { base: string; index: number };
};

/** A computer download under way: layers landed of layers counted, 0 of 0 until the runtime says. */
type Pulling = { done: number; total: number };

/**
 * One thread's conversation, folded by event id.
 *
 * A stream is append-only and superseding: a tool call moving from pending to
 * completed is a second line with the same id. Folding is the reader's job, so
 * every reader agrees on what the thread says, and it is also what makes a
 * reconnect's second snapshot harmless.
 */
type ThreadState = {
	events: TranscriptEvent[];
	streaming: Streaming[];
	loaded: boolean;
	/** A computer download, drawn on a teammate's button: only a DM hears of one. */
	pulling: Pulling | null;
	/** Older lines are on the desk that this window has not loaded yet. */
	more: boolean;
	/**
	 * Why the desk would not open this thread's subscription, while it stays
	 * unopened: what is shown is not live. Asked for again when the connection
	 * next opens, and cleared by the snapshot that answers it.
	 */
	refused: string | null;
};

/** A thread's words arriving: the one live delta every kind is sent. */
export type ThreadDelta = Extract<StreamDelta, { type: "thread_delta" }>;

/** The state with what the store keeps beside it, so a reconnect's snapshot does not lose the pages loaded above it. */
type Held = ThreadState & {
	/** Lines loaded above the window by `earlier`, oldest first: the first of `events`, as many as there are here. */
	older: TranscriptEvent[];
	olderMore: boolean;
};

/** What can happen to a thread's lines on this window. */
export type Fold =
	/** `more`: the desk said it left older lines out of this snapshot. */
	| { type: "snapshot"; items: TranscriptEvent[]; more?: boolean }
	| { type: "event"; item: TranscriptEvent }
	| { type: "words"; deltas: ThreadDelta[] }
	| { type: "page"; events: TranscriptEvent[]; more: boolean }
	| { type: "pull"; pulling: Pulling | null }
	| { type: "refused"; reason: string }
	| { type: "left" };

export const NOTHING_YET: Held = { events: [], streaming: [], loaded: false, pulling: null, more: false, refused: null, older: [], olderMore: false };

/**
 * The one place a thread's state changes, whatever its kind: a snapshot (a
 * connect, or a reconnect's second one) replaces the window and keeps the
 * pages above it, an event lands by id, and words stream until the line
 * that carries them is written. Returns `held` itself when nothing changed.
 */
export function reduceThread(held: Held, fold: Fold): Held {
	switch (fold.type) {
		case "snapshot": {
			// A snapshot is a (re)connect: a download that ended while the
			// socket was down said so on a frame nobody heard. Still going,
			// its next report draws the ring again. What was streaming is
			// either in the snapshot now or will stream again.
			const window = foldById(fold.items);
			const inWindow = new Set(window.map((one) => one.id));
			const older = held.older.filter((one) => !inWindow.has(one.id));
			const more = older.length > 0 ? held.olderMore : fold.more === true || window.length >= WINDOWED;
			return { ...held, events: [...older, ...window], streaming: [], pulling: null, loaded: true, more, older, refused: null };
		}
		case "event":
			// The durable line has landed, so the bubble Hotline was drawing
			// for it is no longer the best thing it has; what it was
			// drawing after that bubble stays until its own line lands. A
			// turn's end is the last of its lines: words still drawn then
			// never got one (stopped, or the agent restarted, mid-sentence),
			// and drawn on they would sit under every turn after it.
			return {
				...held,
				events: mergeInWindow(held.events, fold.item, held.more),
				streaming: fold.item.kind === "turn" ? [] : settle(held.streaming, fold.item),
			};
		case "words": {
			let streaming = held.streaming;
			for (const delta of fold.deltas) {
				if (alreadyWritten(held.events, streaming, delta.messageId)) continue;
				streaming = append(streaming, delta);
			}
			return streaming === held.streaming ? held : { ...held, streaming };
		}
		case "page": {
			const known = new Set(held.events.map((one) => one.id));
			const page = foldById(fold.events).filter((one) => !known.has(one.id));
			return { ...held, events: [...page, ...held.events], older: [...page, ...held.older], olderMore: fold.more, more: fold.more };
		}
		case "pull":
			return { ...held, pulling: fold.pulling };
		case "refused":
			return held.refused === fold.reason ? held : { ...held, refused: fold.reason };
		case "left": {
			// Kept for the next visit, but what was mid-stream is no longer
			// known. And of its lines, only the window a visit opens on: the
			// pages loaded above it run to megabytes in a long thread (every
			// capture of a screen is in them as text), they would be held for
			// each thread left behind, and coming back opens on the last
			// lines whatever was loaded. The way up asks the desk for them
			// again, a page at a time.
			// A refusal was the subscription's, and it is gone.
			if (held.older.length > 0) {
				return { ...held, events: held.events.slice(held.older.length), older: [], olderMore: false, more: true, streaming: [], pulling: null, refused: null };
			}
			return held.streaming.length > 0 || held.pulling !== null || held.refused !== null ? { ...held, streaming: [], pulling: null, refused: null } : held;
		}
	}
}

/**
 * A window opens on a thread's last lines (400 for the window, 200 for a
 * phone seat), not the whole of it: a busy teammate's tape runs to megabytes.
 * A snapshot this long may have more above it; a shorter one is the whole
 * thing, unless the desk says it left older lines out (a window of screen
 * captures is cut to a budget of bytes, however few lines that leaves).
 */
const WINDOWED = 200;

/** How long the lines behind one that landed wait to land together: a frame of the screen. */
export const BURST_MS = 16;

/** How long a thread nobody is showing stays subscribed, so coming back to it draws at once. */
const LINGER_MS = 60_000;
/** Threads kept in memory once unsubscribed, newest first, so a return draws the last known state. */
const KEEP = 8;

/** Whether two names are the same thread. */
export const sameThread = (a: ThreadId, b: ThreadId): boolean => a.kind === b.kind && a.key === b.key;

/** A teammate's main conversation. */
export const dmOf = (personaId: string): ThreadId => ({ kind: "dm", key: personaId });

/**
 * One thread, shared by every pane that shows it.
 *
 * The conversation, the work card beside it and the dock read the same store,
 * so the desk sends the snapshot once and every delta is folded once. When the
 * last reader goes the subscription lingers for a minute, and after that the
 * window's folded events are kept (up to KEEP threads), so switching back
 * draws its last lines while the new snapshot is on its way instead of an
 * empty column. The pages loaded above the window are let go then.
 *
 * Streaming deltas arrive a word or two at a time, often faster than the
 * screen draws. They are queued and folded once per animation frame, so a
 * reply publishes at most once per frame, and only when whole bubbles or
 * visible thoughts change. The first reply delta also signals writing.
 *
 * A written line is folded as it lands, with the words queued before it.
 * When a turn ends, though, its reply is written down a line a bubble, a
 * hundred in one burst for a long one, and each publish is a render of
 * every pane that reads the thread, done before the socket hears its next
 * frame. So the lines that come within BURST_MS of one that landed wait
 * that long and land together.
 */
export class ThreadStore {
	private held: Held = NOTHING_YET;
	state: ThreadState = NOTHING_YET;
	private paging: Promise<void> | null = null;
	private readonly listeners = new Set<() => void>();
	private readers = 0;
	private unsub: (() => void) | null = null;
	private linger: ReturnType<typeof setTimeout> | null = null;
	/** Words waiting for the frame and lines waiting out a burst, in the order they came. */
	private queued: Fold[] = [];
	private frame: number | null = null;
	/** Set while a line has just landed: the lines behind it wait for this. */
	private burst: ReturnType<typeof setTimeout> | null = null;

	constructor(
		readonly wire: Wire,
		readonly id: ThreadId,
	) {}

	subscribe = (listener: () => void) => {
		this.listeners.add(listener);
		return () => this.listeners.delete(listener);
	};

	snapshot = () => this.state;

	get idle(): boolean {
		return this.readers === 0 && this.unsub === null;
	}

	acquire() {
		this.readers++;
		if (this.linger !== null) {
			clearTimeout(this.linger);
			this.linger = null;
		}
		if (this.unsub === null) this.open();
	}

	release() {
		this.readers--;
		if (this.readers > 0 || this.linger !== null || this.unsub === null) return;
		this.linger = setTimeout(() => {
			this.linger = null;
			if (this.readers > 0) return;
			this.close();
			forget();
		}, LINGER_MS);
	}

	private apply(fold: Fold) {
		this.publish(reduceThread(this.held, fold));
	}

	private publish(next: Held) {
		if (next === this.held) return;
		this.held = next;
		const visible = visibleThread(this.state, next);
		if (visible === this.state) return;
		this.state = visible;
		for (const listener of this.listeners) listener();
	}

	private open() {
		this.unsub = watchWhenOpen<TranscriptEvent, StreamDelta>(this.wire, { threadId: this.id }, {
			snapshot: (items, more) => {
				this.drop();
				this.apply({ type: "snapshot", items, more: more === true });
			},
			event: (item) => {
				this.queued.push({ type: "event", item });
				if (this.burst !== null) return;
				this.flush();
				// A timer, not a frame: a hidden window draws no frames, and
				// its lines would wait for as long as it stayed hidden.
				this.burst = setTimeout(() => {
					this.burst = null;
					this.flush();
				}, BURST_MS);
			},
			ephemeral: (delta) => {
				// A download is drawn on the computer's button, not in the talk.
				if (delta.type === "computer_pull") {
					this.apply({ type: "pull", pulling: delta.status === "pulling" ? { done: delta.layersDone, total: delta.layersTotal } : null });
					return;
				}
				// The window declared `threads2`: this is the only delta it is sent.
				if (delta.type !== "thread_delta" || !sameThread(delta.thread, this.id)) return;
				this.queued.push({ type: "words", deltas: [delta] });
				this.frame ??= requestAnimationFrame(this.flush);
			},
			refused: (reason) => {
				this.flush();
				this.apply({ type: "refused", reason });
			},
		});
	}

	/**
	 * Loads the lines above the window: one page, or, with `through`, back as
	 * far as that line (a search hit, a quoted reply). One request at a time.
	 */
	earlier = (through?: string): Promise<void> => {
		if (this.paging !== null) return this.paging;
		const first = this.state.events[0];
		if (!this.state.more || first === undefined) return Promise.resolve();
		this.paging = this.wire
			.command("thread.page", { thread: this.id, before: first.id, ...(through !== undefined ? { through } : {}) })
			.then(({ events, more }) => this.apply({ type: "page", events, more }))
			.catch(() => {
				// Nothing is lost: the window keeps what it has and can ask again.
			})
			.finally(() => {
				this.paging = null;
			});
		return this.paging;
	};

	close() {
		if (this.linger !== null) clearTimeout(this.linger);
		this.linger = null;
		this.unsub?.();
		this.unsub = null;
		// The lines still waiting are kept for the next visit.
		this.flush();
		this.drop();
		this.apply({ type: "left" });
	}

	/** Folds what is queued, in the order it came, and publishes once. */
	private flush = () => {
		if (this.frame !== null) cancelAnimationFrame(this.frame);
		this.frame = null;
		if (this.queued.length === 0) return;
		const queued = this.queued;
		this.queued = [];
		let next = this.held;
		for (const fold of queued) next = reduceThread(next, fold);
		this.publish(next);
	};

	private drop() {
		if (this.frame !== null) cancelAnimationFrame(this.frame);
		this.frame = null;
		if (this.burst !== null) clearTimeout(this.burst);
		this.burst = null;
		this.queued = [];
	}
}

/** Raw words stay in Held; readers need whole replies, every thought, and
 * even an empty agent entry to signal that writing has started. Reuse the
 * published objects while that projection is unchanged. */
function visibleThread(previous: ThreadState, held: Held): ThreadState {
	const projected = held.streaming.map((one, index) => {
		const whole = one.kind === "agent" ? wholeBubbles(one.text).trim() : one.text;
		// Keep the closing delimiter for withStreaming, without publishing extra blank lines.
		const text = one.kind === "agent" && whole !== "" ? `${whole}\n\n` : whole;
		const was = previous.streaming[index];
		if (was?.messageId === one.messageId && was.kind === one.kind && was.text === text && was.ts === one.ts
			&& was.bubbleOf?.base === one.bubbleOf?.base && was.bubbleOf?.index === one.bubbleOf?.index) return was;
		return { ...one, text };
	});
	const streaming = projected.length === previous.streaming.length && projected.every((one, index) => one === previous.streaming[index])
		? previous.streaming : projected;
	const { events, loaded, pulling, more, refused } = held;
	if (events === previous.events && streaming === previous.streaming && loaded === previous.loaded && pulling === previous.pulling && more === previous.more && refused === previous.refused) return previous;
	return { events, streaming, loaded, pulling, more, refused };
}

const stores = new Map<string, ThreadStore>();

/** The one-minute grace period is for returning within a team. Never
 * keep a subscription, or a stale permission, from a Space we left. */
export function retireOtherThreads(wires: ReadonlySet<Wire>) {
	for (const [key, store] of stores) {
		if (wires.has(store.wire)) continue;
		stores.delete(key);
		store.close();
	}
}

/** Two desks can each have a thread with the same id; a thread is one desk's. */
function storeFor(deskId: string, id: ThreadId): ThreadStore {
	const key = `${deskId}\u0000${id.kind}\u0000${id.key}`;
	let store = stores.get(key);
	const wire = wireFor(deskId);
	if (store?.wire !== wire) {
		store?.close();
		store = new ThreadStore(wire, id);
	} else {
		stores.delete(key);
	}
	// Most recent last, so the first key is the one to let go of.
	stores.set(key, store);
	return store;
}

/** Lets go of the longest-unvisited threads nobody is reading, beyond KEEP. */
function forget() {
	for (const [id, store] of stores) {
		if (stores.size <= KEEP) break;
		if (store.idle) stores.delete(id);
	}
}

const NOBODY = { subscribe: () => () => {}, snapshot: () => NOTHING_YET as ThreadState };

/** What a reader of a thread can do to it, bound to its name. */
export type ThreadHandle = ThreadState & {
	earlier(through?: string): Promise<void>;
	/** Says something in it: a work thread, or the main conversation. */
	prompt(text: string, attachments?: Attachment[]): Promise<null>;
	/** The person's Stop: the turn in flight, and in a work thread the colleague's work it was doing; the thread stays as it was. */
	cancel(): Promise<null>;
	/** The person's Interrupt (Esc): only the turn is cut, and in a work thread the work goes on with their next line. */
	interrupt(): Promise<null>;
	/** Ends a work thread, its transcript kept. */
	close(): Promise<null>;
	/** A parked or closed work thread, live again. */
	resume(): Promise<ThreadSummary>;
};

/**
 * Any thread by its name, whatever its kind: the main conversation, a work
 * thread, an exchange between two teammates, a subagent's run, a call. One
 * subscription (`{threadId}`), one fold, one set of verbs. `null` is no thread
 * yet, and reads as an empty one.
 */
export function useThread(id: ThreadId | null): ThreadHandle {
	// The active desk's: switching desks remounts the window, and the
	// store it comes back to is the other desk's.
	const deskId = activeDeskId() ?? "";
	const kind = id?.kind;
	const key = id?.key;
	const store = useMemo(() => (kind === undefined || key === undefined ? null : storeFor(deskId, { kind, key })), [deskId, kind, key]);
	useEffect(() => {
		if (store === null) return;
		store.acquire();
		return () => store.release();
	}, [store]);
	const state = useSyncExternalStore(store?.subscribe ?? NOBODY.subscribe, store?.snapshot ?? NOBODY.snapshot);
	const thread = useMemo(() => (kind === undefined || key === undefined ? null : { kind, key }), [kind, key]);
	const there = useCallback(
		<T,>(use: (wire: Wire, thread: ThreadId) => Promise<T>): Promise<T> =>
			thread === null || store === null ? Promise.reject(new Error("No thread is open.")) : use(store.wire, thread),
		[store, thread],
	);
	return useMemo(
		() => ({
			...state,
			earlier: store?.earlier ?? (() => Promise.resolve()),
			prompt: (text, attachments) =>
				there((wire, thread) => wire.command("thread.prompt", { thread, text, ...(attachments !== undefined && attachments.length > 0 ? { attachments } : {}) })),
			cancel: () => there((wire, thread) => wire.command("thread.cancel", { thread })),
			interrupt: () => there((wire, thread) => wire.command("thread.cancel", { thread, interrupt: true })),
			close: () => there((wire, thread) => wire.command("thread.close", { thread })),
			resume: () => there((wire, thread) => wire.command("thread.continue", { thread })),
		}),
		[state, store, there],
	);
}

/**
 * A card in any thread is answered the same way: by naming the thread and
 * the card, on the desk whose thread it is, the one on screen unless said.
 */
export function answerCard(thread: ThreadId, answer: ThreadAnswer, deskId: string = activeDeskId() ?? ""): Promise<null> {
	return wireFor(deskId).command("thread.answer", { thread, answer });
}

/**
 * Reads one desk's thread from outside a component, sharing the store its
 * panes read (`storeFor`): `onChange` hears each move, `events` says what
 * it holds now, and `stop` lets it go as a pane unmounting does.
 */
export function watchThread(deskId: string, id: ThreadId, onChange: () => void): { events(): readonly TranscriptEvent[]; stop(): void } {
	const store = storeFor(deskId, id);
	const unsubscribe = store.subscribe(onChange);
	store.acquire();
	return {
		events: () => store.state.events,
		stop: () => {
			unsubscribe();
			store.release();
		},
	};
}

/**
 * Subscribe only once the socket is open.
 *
 * The race: a restored teammate mounts Conversation in the same turn as
 * wire.connect(), so useThread calls subscribe() while the socket is still
 * CONNECTING. send() returns false. React then remounts (Strict Mode, or
 * the roster snapshot replacing a stub), the cleanup drops the live
 * entry, and onopen replays an empty map. The column stays on "Nothing
 * said yet" until the row is clicked again. Waiting for `open` means
 * the subscribe is sent once, when it can land.
 */
function watchWhenOpen<Item, Ephemeral = never>(
	wire: Wire,
	target: Target,
	handlers: {
		snapshot(items: Item[], more?: boolean): void;
		event(item: Item): void;
		ephemeral?(frame: Ephemeral): void;
		refused?(reason: string): void;
	},
): () => void {
	let unsub: (() => void) | undefined;
	const stop = wire.onConnection((state: Connection) => {
		if (state !== "open" || unsub) return;
		unsub = wire.subscribe(target, handlers);
	});
	return () => {
		stop();
		unsub?.();
	};
}

/** What a conversation says while the desk will not open it: a few words, and the desk's reason. */
export function notUpdating(reason: string | null): string | null {
	return reason === null ? null : `This conversation isn't updating. ${reason}`;
}

function foldById(items: TranscriptEvent[]): TranscriptEvent[] {
	const byId = new Map<string, TranscriptEvent>();
	for (const item of items) byId.set(item.id, item);
	return [...byId.values()];
}

/**
 * `merge`, for a window that may not hold the whole tape: a rewrite of a line
 * above the window (a chapter closing, an old card answered) is not new, and
 * does not belong at the bottom. It is left for when that line is loaded.
 */
function mergeInWindow(known: TranscriptEvent[], item: TranscriptEvent, more: boolean): TranscriptEvent[] {
	const first = known[0];
	if (more && first !== undefined && item.ts < first.ts && !known.some((one) => one.id === item.id)) return known;
	return merge(known, item);
}

function merge(known: TranscriptEvent[], item: TranscriptEvent): TranscriptEvent[] {
	const at = known.findIndex((one) => one.id === item.id);
	if (at === -1) return [...known, item];
	const next = known.slice();
	next[at] = item;
	return next;
}

/**
 * A written line replaces the streamed bubble it covers. The desk writes one
 * reply as bubbles `m`, `m-2`, `m-3`, each its own frame, so the streamed text
 * after the covered bubble is kept as a remainder under the ids the siblings
 * will carry; each sibling then replaces exactly its own piece.
 */
export function settle(live: Streaming[], item: TranscriptEvent): Streaming[] {
	const at = live.findIndex((one) => one.messageId === item.id);
	if (at === -1) return live;
	const streamed = live[at]!;
	const next = live.slice();
	next.splice(at, 1);
	if (streamed.kind !== "agent" || item.kind !== "agent") return next;
	const base = streamed.bubbleOf?.base ?? streamed.messageId;
	const index = streamed.bubbleOf?.index ?? 0;
	const cut = pacedLive(streamed.text);
	for (let k = 1; k < cut.length; k++) {
		if (cut.slice(0, k).join("\n\n") !== item.text) continue;
		next.splice(at, 0, {
			messageId: bubbleId(base, index + k),
			kind: "agent",
			ts: streamed.ts,
			text: cut.slice(k).join("\n\n"),
			bubbleOf: { base, index: index + k },
		});
		break;
	}
	return next;
}

/**
 * Whether words for this message come after its line was written. The desk
 * sends a thread's words and its lines on two channels and its socket takes
 * whichever is ready first, so a reply's last words can land after the reply
 * and after its turn's end. The line holds every word they carried; drawn,
 * they would be the reply a second time, under the written bubbles' ids, at
 * the bottom of the conversation until the next turn ended. Words still
 * streaming have no line yet (it settles them as it lands), so only a
 * message's first words are looked up.
 */
function alreadyWritten(events: TranscriptEvent[], streaming: Streaming[], messageId: string): boolean {
	if (streaming.some((one) => one.messageId === messageId)) return false;
	return events.some((one) => one.id === messageId);
}

/** Words arriving become a bubble of the kind they are, keyed by the id the real line will carry. */
export function append(live: Streaming[], delta: ThreadDelta): Streaming[] {
	const kind = delta.kind === "text" ? "agent" : "thought";
	const at = live.findIndex((one) => one.messageId === delta.messageId);
	if (at === -1) return [...live, { messageId: delta.messageId, kind, text: delta.text, ts: Date.now() }];
	const next = live.slice();
	next[at] = { ...live[at]!, text: live[at]!.text + delta.text };
	return next;
}
