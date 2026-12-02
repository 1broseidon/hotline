import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { InboxItem, InboxView, TranscriptEvent } from "../src/generated/contract";
import { installDom } from "./dom";

// A teammate the person rarely talks to has a conversation full of
// machinery: quiet turns its inbox woke, turns its agent refused. What the
// window draws of it: a time only over something drawn, never two in a row;
// a refusal as one line that says why, a run of them as one; a chapter only
// when something is in it or something says what started it, or it is the
// latest. The shapes are Mabel's and Huck's tapes on the dev desk, 2026-11-20.

const { wire } = await import("../src/wire");
const { chapterOrigins, foldRefusals, layRows, refusalWords } = await import("../src/tapeRows");
const { toBlocks } = await import("../src/transcriptFolds");
const { withoutUnsaidTurns } = await import("../src/scheduledRuns");

const M = 60_000;
const T0 = new Date(2026, 10, 20, 19, 0).getTime();
const people = new Map([
	["goldie", { name: "Goldie" }],
	["huck", { name: "Huck" }],
]);

const chapter = (id: string, ts: number): TranscriptEvent => ({ kind: "chapter", id, ts, backendId: "agent" });
const user = (id: string, ts: number, text = "Hi"): TranscriptEvent => ({ kind: "user", id, ts, text, receipt: "read", client: "phone" });
const agent = (id: string, ts: number, text = "Hello."): TranscriptEvent => ({ kind: "agent", id, ts, text });
const end = (id: string, ts: number, quiet = false): TranscriptEvent => ({ kind: "turn", id, ts, stopReason: "end_turn", ...(quiet ? { quiet } : {}) });
const said = (id: string, ts: number, text: string): TranscriptEvent => ({ kind: "thought", id, ts, text, said: true });
const sent = (id: string, ts: number): TranscriptEvent => ({ kind: "inbox_sent", id, ts, item: `reply-${id}`, to: "goldie", title: "got it" });
const refused = (id: string, ts: number): TranscriptEvent => ({ kind: "turn", id, ts, stopReason: "refusal", quiet: true });
const QUOTA = (left: string) => `Usage Limit Reached\n\nYou have reached your current quota for this period. Your limit will reset in ${left}.`;

/** A quiet turn the inbox woke that put nothing in the chat: it answers Goldie and ends. */
const quietTurn = (id: string, ts: number): TranscriptEvent[] => [said(`${id}-said`, ts, "Replied to Goldie."), sent(`${id}-sent`, ts + 1000), end(`${id}-end`, ts + 2000, true)];

/** The blocks the teammate's own conversation lays out, as Transcript makes them. */
const laid = (events: TranscriptEvent[], origins: ReadonlyMap<string, unknown> = new Map()) => layRows(foldRefusals(withoutUnsaidTurns(toBlocks(events), new Set())), origins);
const ids = (events: TranscriptEvent[]) => {
	const { blocks, stamped } = laid(events);
	return blocks.map((block) => {
		const id = block.kind === "event" ? block.event.id : block.id;
		return stamped.has(id) ? `@${id}` : id;
	});
};

function item(id: string, offered: number, extra: Partial<InboxItem> = {}): InboxItem {
	return {
		id,
		ts: offered - 3000,
		from: "goldie",
		fromThread: { kind: "dm", key: "goldie" },
		to: "mabel",
		title: `Title of ${id}`,
		body: "",
		wants: "answer",
		state: "closed",
		outcome: "answered",
		receipts: [{ state: "new", at: offered - 3000 }],
		senderTold: 1,
		offered,
		...extra,
	};
}

describe("times over rows", () => {
	test("turns that left nothing drawn hold no time: Mabel's three stacked times are one, over the message that follows", () => {
		const events = [
			chapter("ch", T0),
			user("yo", T0 + 1000, "Yo"),
			agent("yo-back", T0 + 5000, "Yo. What's going on?"),
			end("yo-end", T0 + 5100),
			...quietTurn("q1", T0 + 79 * M),
			...quietTurn("q2", T0 + 254 * M),
			user("weekend", T0 + 326 * M, "What's on the plan for this weekend"),
			agent("weekend-back", T0 + 327 * M),
			end("weekend-end", T0 + 328 * M),
		];
		expect(ids(events)).toEqual(["ch", "yo", "yo-back", "@weekend", "weekend-back"]);
	});

	test("never two times in a row, whatever lies between: every time is over a row that draws something", () => {
		const events: TranscriptEvent[] = [agent("a", T0), end("a-end", T0 + 1)];
		for (let at = 1; at <= 6; at++) events.push(...quietTurn(`q${at}`, T0 + at * 30 * M));
		events.push(agent("b", T0 + 300 * M), end("b-end", T0 + 300 * M + 1), ...quietTurn("q7", T0 + 400 * M), agent("c", T0 + 401 * M));
		const { blocks, stamped } = laid(events);
		expect([...stamped]).toEqual(["a", "b", "c"]);
		expect(blocks.map((block) => (block.kind === "event" ? block.event.id : block.id))).toEqual(["a", "b", "c"]);
	});

	test("in the window, the quiet turns between draw no row, and one time stands over the next message", async () => {
		await draw([chapter("ch", T0), user("yo", T0 + 1000, "Yo"), agent("yo-back", T0 + 5000), end("yo-end", T0 + 5100), ...quietTurn("q1", T0 + 79 * M), ...quietTurn("q2", T0 + 254 * M), user("weekend", T0 + 326 * M, "Weekend?")]);
		const stamps = [...container.querySelectorAll(".tape-stamp")];
		expect(stamps).toHaveLength(1);
		expect(stamps[0]!.closest(".tape-row")?.getAttribute("data-event-id")).toBe("weekend");
		expect([...container.querySelectorAll(".tape-column > .tape-row")].every((row) => row.textContent !== "")).toBe(true);
	});
});

describe("refusals", () => {
	test("a refusal's reason is its first sentence, in sentence case, with the whole message kept only when it says more", () => {
		expect(refusalWords(QUOTA("1 hour, 19 minutes"))).toEqual({ reason: "Usage limit reached", detail: QUOTA("1 hour, 19 minutes") });
		expect(refusalWords("I can't help with that.")).toEqual({ reason: "I can't help with that", detail: undefined });
		expect(refusalWords("Claude API Error")).toEqual({ reason: "Claude API Error", detail: undefined });
	});

	test("Huck's eight refusals are one line with the reason, the count and the span, its words folded in rather than a path of their own", async () => {
		const events: TranscriptEvent[] = [chapter("ch", T0)];
		const times = [0, 0.1, 3, 3.1, 60, 62, 74, 74.1].map((minutes) => T0 + minutes * M);
		for (const [at, ts] of times.entries()) events.push(said(`s${at}`, ts, QUOTA(`${80 - at} minutes`)), refused(`r${at}`, ts + 500));
		await draw(events);
		const lines = [...container.querySelectorAll("[data-kind=refusal]")];
		expect(lines).toHaveLength(1);
		const line = lines[0]!;
		expect(line.querySelector(".error-line-title")?.textContent).toBe("Couldn't answer");
		const span = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" }).formatRange(times[0]! + 500, times[7]! + 500);
		expect(line.querySelector(".error-line-said")?.textContent).toBe(`Usage limit reached · 8 times, ${span}`);
		// Seen without a press; the whole of the latest message behind one.
		expect(line.tagName).toBe("DETAILS");
		expect(line.querySelector("summary")?.textContent).toContain("Usage limit reached");
		expect(line.querySelector("p")?.textContent).toBe(QUOTA("73 minutes"));
		// No mono word, no empty caption, no time between them.
		expect(container.textContent).not.toContain("refusal");
		expect(container.querySelector(".steps-caption")).toBeNull();
		expect(container.querySelectorAll(".tape-stamp")).toHaveLength(0);
	});

	test("refusals for different reasons, or with a message between, stay their own lines; one with nothing more to say opens nothing", () => {
		const blocks = foldRefusals(
			toBlocks([
				said("s1", T0, QUOTA("1 hour")),
				refused("r1", T0 + 1),
				said("s2", T0 + 2, "I can't help with that."),
				refused("r2", T0 + 3),
				agent("a", T0 + 4),
				said("s3", T0 + 5, "I can't help with that."),
				refused("r3", T0 + 6),
				refused("r4", T0 + 7),
			]),
		);
		expect(blocks.map((block) => (block.kind === "refusal" ? [block.id, block.reason ?? null, block.count, block.detail !== undefined] : block.kind))).toEqual([
			["r1", "Usage limit reached", 1, true],
			["r2", "I can't help with that", 1, false],
			"event",
			["r3", "I can't help with that", 1, false],
			["r4", null, 1, false],
		]);
	});

	test("refusals that open with the same sentence but say different things stay apart, each keeping its words", () => {
		const blocks = foldRefusals(toBlocks([said("s1", T0, "I can't do that. Reason A."), refused("r1", T0 + 1), said("s2", T0 + 2, "I can't do that. Totally different reason B."), refused("r2", T0 + 3)]));
		expect(blocks.map((block) => (block.kind === "refusal" ? [block.id, block.count, block.detail] : block.kind))).toEqual([
			["r1", 1, "I can't do that. Reason A."],
			["r2", 1, "I can't do that. Totally different reason B."],
		]);
	});

	test("a refused turn's private thinking, or an older tape's unflagged reply, stays as its path", () => {
		const thought: TranscriptEvent = { kind: "thought", id: "t1", ts: T0, text: "Thinking it over." };
		const blocks = foldRefusals(toBlocks([thought, refused("r1", T0 + 1)]));
		expect(blocks.map((block) => block.kind)).toEqual(["steps", "refusal"]);
	});
});

describe("chapters", () => {
	test("a chapter with nothing drawn in it is not drawn, but the latest one always is", () => {
		const events = [
			chapter("ch1", T0),
			user("u", T0 + 1000),
			agent("a", T0 + 2000),
			end("e", T0 + 3000),
			chapter("ch2", T0 + 60 * M),
			...quietTurn("q1", T0 + 60 * M + 10),
			chapter("ch3", T0 + 120 * M),
			...quietTurn("q2", T0 + 120 * M + 10),
		];
		expect(ids(events)).toEqual(["ch1", "u", "a", "ch3"]);
	});

	test("a chapter with nothing drawn is drawn when something says what started it", () => {
		const events = [chapter("ch1", T0), ...quietTurn("q1", T0 + 10), chapter("ch2", T0 + 60 * M)];
		const { blocks } = laid(events, new Map([["ch1", ["item"]]]));
		expect(blocks.map((block) => (block.kind === "event" ? block.event.id : block.id))).toEqual(["ch1", "ch2"]);
	});

	test("what started a chapter: the item its quiet first turn was offered, or the one the desk names on what it raised; never one the person started", () => {
		const items = new Map(
			[item("woke", T0 + 10), item("later", T0 + 30 * M), item("named", T0 - 120 * M), item("other", T0 + 61 * M + 5, { to: "huck" })].map((one) => [one.id, one]),
		);
		const events: TranscriptEvent[] = [
			agent("before", T0 - 10 * M),
			// Offered at the first turn's start: it woke it.
			chapter("ch1", T0),
			...quietTurn("q1", T0 + 20),
			// The desk names the item on a card the turn raised.
			chapter("ch2", T0 + 60 * M),
			{ kind: "human_action", id: "ask", ts: T0 + 60 * M + 100, actionId: "x", title: "Sign in", status: "pending", fromItem: "named" } as unknown as TranscriptEvent,
			end("e2", T0 + 61 * M, true),
			// The person started this one, and an item offered then is not its origin.
			chapter("ch3", T0 + 120 * M),
			user("u", T0 + 120 * M + 10),
			end("e3", T0 + 121 * M),
		];
		expect([...chapterOrigins(events, items, "mabel")]).toEqual([
			["ch1", ["woke"]],
			["ch2", ["named"]],
		]);
	});

	test("the window says it under the chapter in one quiet line that opens the item", async () => {
		const opened: string[] = [];
		const view: InboxView = { personaId: "mabel", open: [], closed: [item("phone-check", T0 + 10, { title: "Phone inbox UI check" })], sent: [], unread: 0 };
		spyOn(wire, "subscribe").mockImplementation(((target: { inbox?: string }, handlers: { snapshot(items: unknown): void }) => {
			if (target.inbox === "mabel") handlers.snapshot(view);
			return () => {};
		}) as typeof wire.subscribe);
		await draw([chapter("old", T0 - 60 * M), user("u", T0 - 59 * M), chapter("ch", T0), ...quietTurn("q", T0 + 20)], { onOpenInboxItem: (id: string) => opened.push(id) });
		const line = container.querySelector<HTMLButtonElement>(".link-row[data-kind=chapter-origin]")!;
		expect(line.closest(".tape-row")?.getAttribute("data-event-id")).toBe("ch");
		expect(line.querySelector(".link-row-words")?.textContent).toBe("Picked up a question from Goldie ·Phone inbox UI check");
		await act(async () => line.click());
		expect(opened).toEqual(["phone-check"]);
	});
});

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

let act: typeof import("react").act;
let root: Root | null;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
let restores: (() => void)[] = [];

beforeEach(async () => {
	({ teardown } = installDom({ ResizeObserver: NoResize, requestAnimationFrame: () => 0, cancelAnimationFrame: () => {} }));
	act = (await import("react")).act;
	const { createRoot } = await import("react-dom/client");
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
	const command = spyOn(wire, "command").mockImplementation((() => new Promise(() => {})) as unknown as typeof wire.command);
	restores = [() => command.mockRestore()];
});

afterEach(async () => {
	await act(async () => root?.unmount());
	root = null;
	for (const restore of restores) restore();
	(wire.subscribe as unknown as { mockRestore?: () => void }).mockRestore?.();
	await teardown();
});

async function draw(events: TranscriptEvent[], extra: Record<string, unknown> = {}) {
	const { Transcript } = await import("../src/components/Transcript");
	await act(async () => root!.render(<Transcript personaId="mabel" name="Mabel" people={people} events={events} streaming={[]} live={false} focus={null} {...extra} />));
}
