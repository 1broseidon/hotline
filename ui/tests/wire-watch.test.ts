import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { TranscriptEvent } from "../src/generated/contract";
import { Wire } from "../src/wire";

/*
 * task-581: a conversation on a paired desk went silent. The window sent the
 * one subscription a conversation opens on twice under one id, the desk
 * refused the second as already open, and the window took the refusal as
 * nothing at all: the conversation looked live and was not.
 */

/** A socket the test drives: it records what the window sends and says what the core answers. */
class FakeSocket {
	static readonly OPEN = 1;
	static all: FakeSocket[] = [];
	readyState = 1;
	sent: Record<string, unknown>[] = [];
	onopen: (() => void) | null = null;
	onmessage: ((message: { data: string }) => void) | null = null;
	onclose: (() => void) | null = null;
	onerror: (() => void) | null = null;
	constructor(readonly url: string) {
		FakeSocket.all.push(this);
	}
	send(data: string) {
		this.sent.push(JSON.parse(data) as Record<string, unknown>);
	}
	close() {
		if (this.readyState === 3) return;
		this.readyState = 3;
		this.onclose?.();
	}
	async answer(frame: Record<string, unknown>) {
		this.onmessage?.({ data: JSON.stringify(frame) });
		await new Promise((resolve) => setTimeout(resolve, 0));
	}
	/** The socket opens and the core takes the window's hello. */
	async open() {
		this.onopen?.();
		const hello = this.sent.find((frame) => frame["cmd"] === "client.hello")!;
		await this.answer({ id: hello["id"], ok: true, result: { capabilities: ["threads2"] } });
	}
	subs() {
		return this.sent.filter((frame) => "sub" in frame);
	}
}

const real = globalThis.WebSocket;
beforeEach(() => {
	FakeSocket.all = [];
	(globalThis as { WebSocket: unknown }).WebSocket = FakeSocket;
	// desks.ts reads what the shell put on the window as it loads.
	(globalThis as { window?: unknown }).window ??= {};
});
afterEach(() => {
	(globalThis as { WebSocket: unknown }).WebSocket = real;
});

const thread = { kind: "dm" as const, key: "9cb1d506" };
const line: TranscriptEvent = { kind: "user", id: "u1", ts: 1, text: "Are you there?" };

test("a conversation opened before the connection is open is asked for once when it opens, not twice", async () => {
	const { ThreadStore } = await import("../src/tape");
	const wire = new Wire({ origin: "ws://desk", token: "t" });
	wire.connect();
	// A restored teammate's conversation mounts while the socket dials.
	const store = new ThreadStore(wire, thread);
	store.acquire();
	const socket = FakeSocket.all[0]!;
	await socket.open();
	expect(socket.subs()).toEqual([{ id: expect.any(Number), sub: { threadId: thread } }]);
	wire.close();
});

test("everything still watched is asked for once on each new socket", async () => {
	const { ThreadStore } = await import("../src/tape");
	const wire = new Wire({ origin: "ws://desk", token: "t" });
	wire.subscribe({ view: "roster" }, { snapshot() {}, event() {} });
	wire.connect();
	new ThreadStore(wire, thread).acquire();
	const first = FakeSocket.all[0]!;
	await first.open();
	expect(first.subs()).toHaveLength(2);
	first.close();
	await new Promise((resolve) => setTimeout(resolve, 300));
	const second = FakeSocket.all[1]!;
	await second.open();
	expect(second.subs().map((frame) => frame["id"]).sort()).toEqual(first.subs().map((frame) => frame["id"]).sort());
	wire.close();
});

test("a watch is not asked for before the core has taken the window's hello", async () => {
	const wire = new Wire({ origin: "ws://desk", token: "t" });
	wire.connect();
	const socket = FakeSocket.all[0]!;
	socket.onopen?.();
	// The socket is open; the hello is not answered yet.
	wire.subscribe({ threadId: thread }, { snapshot() {}, event() {} });
	expect(socket.subs()).toHaveLength(0);
	const hello = socket.sent.find((frame) => frame["cmd"] === "client.hello")!;
	await socket.answer({ id: hello["id"], ok: true, result: { capabilities: ["threads2"] } });
	expect(socket.subs()).toHaveLength(1);
	wire.close();
});

test("a refused watch says the conversation is not updating, and is asked for again when the connection next opens", async () => {
	const { ThreadStore } = await import("../src/tape");
	const quiet = spyOn(console, "error").mockImplementation(() => {});
	const wire = new Wire({ origin: "ws://desk", token: "t" });
	wire.connect();
	const store = new ThreadStore(wire, thread);
	store.acquire();
	const first = FakeSocket.all[0]!;
	await first.open();
	const id = first.subs()[0]!["id"];
	await first.answer({ id, ok: false, error: "That teammate is not on this desk." });
	expect(store.state.refused).toBe("That teammate is not on this desk.");

	first.close();
	await new Promise((resolve) => setTimeout(resolve, 300));
	const second = FakeSocket.all[1]!;
	await second.open();
	expect(second.subs()).toEqual([{ id, sub: { threadId: thread } }]);
	await second.answer({ id, ok: true });
	await second.answer({ sub: id, snapshot: [line] });
	expect(store.state.refused).toBeNull();
	expect(store.state.events).toEqual([line]);
	quiet.mockRestore();
	wire.close();
});

test("the conversation says, in a few words, that it is not updating", async () => {
	const { notUpdating } = await import("../src/tape");
	expect(notUpdating(null)).toBeNull();
	expect(notUpdating("That teammate is not on this desk.")).toBe("This conversation isn't updating. That teammate is not on this desk.");
});

test("a short snapshot the desk cut to its budget offers the lines above it, and an empty page takes the offer back", async () => {
	const { ThreadStore } = await import("../src/tape");
	const wire = new Wire({ origin: "ws://desk", token: "t" });
	wire.connect();
	const store = new ThreadStore(wire, thread);
	store.acquire();
	const socket = FakeSocket.all[0]!;
	await socket.open();
	const id = socket.subs()[0]!["id"];
	await socket.answer({ id, ok: true });

	// A desk before the budget, or a thread within it: a short snapshot is the whole thread.
	await socket.answer({ sub: id, snapshot: [line] });
	expect(store.state.more).toBe(false);

	// The desk left older lines out of the window: they are offered however few lines it opened with.
	await socket.answer({ sub: id, snapshot: [line], more: true });
	expect(store.state.more).toBe(true);

	const paging = store.earlier();
	const page = socket.sent.find((frame) => frame["cmd"] === "thread.page")!;
	expect(page["params"]).toEqual({ thread, before: "u1" });
	await socket.answer({ id: page["id"], ok: true, result: { events: [], more: false } });
	await paging;
	expect(store.state.more).toBe(false);
	expect(store.state.events).toEqual([line]);
	store.release();
	wire.close();
});
