import { describe, expect, test } from "bun:test";
import type { TranscriptEvent } from "../src/generated/contract";

// The store reaches for the window's desks; folding needs none of them.
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) }, localStorage: { getItem: () => null, setItem: () => {} } });
const { append, dmOf, NOTHING_YET, reduceThread, sameThread, settle } = await import("../src/tape");
const transcriptFolds = await import("../src/transcriptFolds");
type Fold = Parameters<typeof reduceThread>[1];

const said = (id: string, text = id, extra: object = {}) => ({ kind: "agent", id, ts: 1, text, ...extra }) as TranscriptEvent;
const tool = (id: string, status: string) => ({ kind: "tool", id, ts: 1, title: "read", status }) as unknown as TranscriptEvent;
const run = (folds: Fold[]) => folds.reduce(reduceThread, NOTHING_YET);
const words = (messageId: string, text: string, kind: "text" | "thought" = "text"): Fold => ({
	type: "words",
	deltas: [{ type: "thread_delta", thread: dmOf("p"), messageId, kind, text }],
});

describe("a thread's lines, whatever its kind", () => {
	test("a snapshot opens it, folded by id", () => {
		const held = run([{ type: "snapshot", items: [said("a"), tool("t", "pending"), tool("t", "completed")] }]);
		expect(held.loaded).toBe(true);
		expect(held.events.map((one) => one.id)).toEqual(["a", "t"]);
		expect(held.events[1]).toMatchObject({ status: "completed" });
		expect(held.more).toBe(false);
	});

	test("an event lands by id: new at the bottom, a rewrite in place", () => {
		const held = run([
			{ type: "snapshot", items: [said("a"), said("b")] },
			{ type: "event", item: said("c") },
			{ type: "event", item: said("a", "rewritten") },
		]);
		expect(held.events.map((one) => one.id)).toEqual(["a", "b", "c"]);
		expect(held.events[0]).toMatchObject({ text: "rewritten" });
	});

	test("a thought the desk says after all as the reply stands where it was, once, as a bubble above the turn's steps", () => {
		const { toBlocks } = transcriptFolds;
		const user = { kind: "user", id: "u", ts: 1, text: "fix the build" } as TranscriptEvent;
		const thought = { kind: "thought", id: "m", ts: 4, text: "Fixed it." } as TranscriptEvent;
		const end = { kind: "turn", id: "end", ts: 9, stopReason: "end_turn" } as TranscriptEvent;
		const live = run([
			{ type: "snapshot", items: [user, said("ack"), tool("s1", "completed"), thought, tool("s2", "completed")] },
			{ type: "event", item: said("m", "Fixed it.") },
			{ type: "event", item: said("m-2", "The build is green.") },
			{ type: "event", item: end },
		]);
		const reloaded = run([{ type: "snapshot", items: [user, said("ack"), tool("s1", "completed"), thought, tool("s2", "completed"), said("m", "Fixed it."), said("m-2", "The build is green."), end] }]);
		for (const held of [live, reloaded]) {
			expect(held.events.map((one) => `${one.kind}:${one.id}`)).toEqual(["user:u", "agent:ack", "tool:s1", "agent:m", "tool:s2", "agent:m-2", "turn:end"]);
			const blocks = toBlocks(held.events).map((block) => (block.kind === "steps" ? `steps(${block.items.map((one) => one.id).join(",")})` : block.kind === "event" ? block.event.id : block.kind));
			expect(blocks).toEqual(["u", "ack", "m", "m-2", "steps(s1,s2)", "end"]);
		}
	});

	test("a quiet turn's report, said after all under its thoughts' ids, stands once where it was written, above the turn's quiet steps", () => {
		const { runEnding, toBlocks } = transcriptFolds;
		const user = { kind: "user", id: "u", ts: 1, text: "fix the build" } as TranscriptEvent;
		const ended = { kind: "turn", id: "end", ts: 2, stopReason: "end_turn" } as TranscriptEvent;
		const quietly = (id: string, text: string) => ({ kind: "thought", id, ts: 4, text, said: true }) as TranscriptEvent;
		const before = [user, said("ack"), ended, quietly("look", "Checking what the helper built."), tool("s1", "completed"), quietly("m", "The fix is built."), quietly("m-2", "Shall I ship it?")];
		const back = { kind: "turn", id: "back", ts: 9, stopReason: "end_turn", quiet: true } as TranscriptEvent;
		const live = run([
			{ type: "snapshot", items: before },
			{ type: "event", item: said("m", "The fix is built.") },
			{ type: "event", item: said("m-2", "Shall I ship it?") },
			{ type: "event", item: back },
		]);
		const reloaded = run([{ type: "snapshot", items: [...before, said("m", "The fix is built."), said("m-2", "Shall I ship it?"), back] }]);
		for (const held of [live, reloaded]) {
			expect(held.events.map((one) => `${one.kind}:${one.id}`)).toEqual(["user:u", "agent:ack", "turn:end", "thought:look", "tool:s1", "agent:m", "agent:m-2", "turn:back"]);
			const blocks = toBlocks(held.events);
			expect(blocks.map((block) => (block.kind === "steps" ? `steps(${block.items.map((one) => one.id).join(",")})` : block.kind === "event" ? block.event.id : block.kind))).toEqual(["u", "ack", "end", "m", "m-2", "steps(look,s1)", "back"]);
			const steps = blocks.find((block) => block.kind === "steps");
			expect(steps?.kind === "steps" ? runEnding(held.events, steps.items) : null).toBe("quiet-written");
		}
	});

	test("a full window may have more above it, a short one is the whole thread", () => {
		const many = Array.from({ length: 200 }, (_, at) => said(`m${at}`));
		expect(run([{ type: "snapshot", items: many }]).more).toBe(true);
		expect(run([{ type: "snapshot", items: many.slice(1) }]).more).toBe(false);
	});

	test("a short snapshot the desk cut to its budget has more above it, until a page says otherwise", () => {
		const cut = run([{ type: "snapshot", items: [said("c"), said("d")], more: true }]);
		expect(cut.more).toBe(true);
		// A short thread from a desk that says nothing of a cut is the whole thread.
		expect(run([{ type: "snapshot", items: [said("c"), said("d")], more: false }]).more).toBe(false);
		// Nothing above after all: the page settles it, and no way up is offered again.
		const settled = reduceThread(cut, { type: "page", events: [], more: false });
		expect(settled.more).toBe(false);
		expect(settled.events.map((one) => one.id)).toEqual(["c", "d"]);
	});

	test("a reconnect's second snapshot keeps the pages loaded above the window", () => {
		const held = run([
			{ type: "snapshot", items: [said("c"), said("d")] },
			{ type: "page", events: [said("a"), said("b")], more: true },
			{ type: "snapshot", items: [said("c"), said("d"), said("e")] },
		]);
		expect(held.events.map((one) => one.id)).toEqual(["a", "b", "c", "d", "e"]);
		expect(held.more).toBe(true);
	});

	test("a page adds only lines not already held, and says whether more remain", () => {
		const held = run([
			{ type: "snapshot", items: [said("c")] },
			{ type: "page", events: [said("b"), said("c")], more: false },
		]);
		expect(held.events.map((one) => one.id)).toEqual(["b", "c"]);
		expect(held.more).toBe(false);
	});

	test("a rewrite of a line above the window is not new, and is not drawn at the bottom", () => {
		const above = { ...said("old"), ts: 0 } as TranscriptEvent;
		const many = Array.from({ length: 200 }, (_, at) => ({ ...said(`m${at}`), ts: 10 + at }) as TranscriptEvent);
		const held = run([{ type: "snapshot", items: many }, { type: "event", item: above }]);
		expect(held.events.some((one) => one.id === "old")).toBe(false);
	});
});

describe("words arriving", () => {
	test("stream as a bubble of their kind, growing, until the line that carries them lands", () => {
		let held = run([{ type: "snapshot", items: [] }, words("m1", "hel"), words("m1", "lo"), words("th", "hmm", "thought")]);
		expect(held.streaming).toEqual([
			{ messageId: "m1", kind: "agent", text: "hello", ts: expect.any(Number) },
			{ messageId: "th", kind: "thought", text: "hmm", ts: expect.any(Number) },
		]);
		held = reduceThread(held, { type: "event", item: said("m1", "hello") });
		expect(held.streaming.map((one) => one.messageId)).toEqual(["th"]);
	});

	test("several deltas in one frame fold in order", () => {
		const deltas = ["a", "b", "c"].map((text) => ({ type: "thread_delta" as const, thread: dmOf("p"), messageId: "m", kind: "text" as const, text }));
		expect(reduceThread(NOTHING_YET, { type: "words", deltas }).streaming).toEqual([{ messageId: "m", kind: "agent", text: "abc", ts: expect.any(Number) }]);
		expect(reduceThread(NOTHING_YET, { type: "words", deltas: [] })).toBe(NOTHING_YET);
	});

	test("a snapshot drops what was mid-stream: it is in the snapshot or will stream again", () => {
		const held = run([words("m", "half"), { type: "snapshot", items: [said("m", "half done")] }]);
		expect(held.streaming).toEqual([]);
	});

	test("the rest of a streamed reply whose first bubble landed stays under the bubbles' ids", () => {
		const one = "The first paragraph says enough to stand as a bubble of its own, with a second sentence.";
		const two = "The second paragraph is as long as the first, so that it is not folded into it.";
		const live = append([], { type: "thread_delta", thread: dmOf("p"), messageId: "m", kind: "text", text: `${one}\n\n${two}` });
		const next = settle(live, said("m", one));
		expect(next).toEqual([{ messageId: "m-2", kind: "agent", text: two, ts: live[0]!.ts, bubbleOf: { base: "m", index: 1 } }]);
	});
});

describe("what happens to a thread nobody is reading", () => {
	test("leaving drops what was mid-stream, and a download, and no line of a thread with no page loaded above its window", () => {
		const held = run([{ type: "snapshot", items: [said("a")] }, words("m", "x"), { type: "pull", pulling: { done: 1, total: 3 } }]);
		const left = reduceThread(held, { type: "left" });
		expect(left.streaming).toEqual([]);
		expect(left.pulling).toBeNull();
		expect(left.events).toBe(held.events);
		expect(reduceThread(left, { type: "left" })).toBe(left);
	});

	test("a thread left behind keeps the window a visit opens on and lets go of the pages loaded above it: the way up asks the desk for them again", () => {
		const capture = { kind: "computer_frame", id: "f", ts: 1, dataUrl: "data:image/png;base64,AAAA" } as TranscriptEvent;
		const held = run([
			{ type: "snapshot", items: [said("c"), said("d")] },
			{ type: "page", events: [said("b"), capture], more: true },
			{ type: "page", events: [said("a")], more: false },
			// Lines that land while it is open are the window's, and one rewritten above it changes no count.
			{ type: "event", item: said("e") },
			{ type: "event", item: said("b", "rewritten") },
		]);
		expect(held.events.map((one) => one.id)).toEqual(["a", "b", "f", "c", "d", "e"]);
		expect(held.more).toBe(false);

		const left = reduceThread(held, { type: "left" });
		expect(left.events.map((one) => one.id)).toEqual(["c", "d", "e"]);
		expect(left.older).toEqual([]);
		// There are lines above again, to be asked for from the first one kept.
		expect(left.more).toBe(true);
		expect(reduceThread(left, { type: "left" })).toBe(left);

		// Back: the snapshot opens the window as on a first visit, and a page lands above it as before.
		const again: Fold[] = [
			{ type: "snapshot", items: [said("c"), said("d"), said("e")] },
			{ type: "page", events: [said("b"), capture], more: true },
		];
		const back = again.reduce(reduceThread, left);
		expect(back.events.map((one) => one.id)).toEqual(["b", "f", "c", "d", "e"]);
		expect(back.more).toBe(true);
	});

	test("a download is a computer's, drawn on its button", () => {
		expect(reduceThread(NOTHING_YET, { type: "pull", pulling: { done: 0, total: 0 } }).pulling).toEqual({ done: 0, total: 0 });
	});
});

test("two names are one thread when kind and key agree", () => {
	expect(sameThread({ kind: "side", key: "s" }, { kind: "side", key: "s" })).toBe(true);
	expect(sameThread({ kind: "side", key: "s" }, { kind: "run", key: "s" })).toBe(false);
	expect(dmOf("ada")).toEqual({ kind: "dm", key: "ada" });
});
