import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { Wire, type Connection } from "../src/wire";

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
	/** The core answers the window's last command. */
	async answer(frame: Record<string, unknown>) {
		this.onmessage?.({ data: JSON.stringify(frame) });
		// The window reacts to an answer on the promise's next turn.
		await new Promise((resolve) => setTimeout(resolve, 0));
	}
}

const real = globalThis.WebSocket;
beforeEach(() => {
	FakeSocket.all = [];
	(globalThis as { WebSocket: unknown }).WebSocket = FakeSocket;
});
afterEach(() => {
	(globalThis as { WebSocket: unknown }).WebSocket = real;
});

/** A wire with one subscription waiting, connected to a fake core, and the states it reports. */
function dial() {
	const wire = new Wire({ origin: "ws://core", token: "t" });
	const states: Connection[] = [];
	wire.onConnection((state) => states.push(state));
	wire.subscribe({ view: "roster" }, { snapshot() {}, event() {} });
	wire.connect();
	const socket = FakeSocket.all[0]!;
	socket.onopen?.();
	const hello = socket.sent.find((frame) => frame["cmd"] === "client.hello");
	return { wire, states, socket, hello: hello! };
}

describe("the window's hello to the core", () => {
	test("opens the connection and asks for everything again once the core takes threads2", async () => {
		const { wire, states, socket, hello } = dial();
		expect(hello["params"]).toEqual({ capabilities: ["threads2", "rosterOptions"] });
		expect(socket.sent.some((frame) => "sub" in frame)).toBe(false);
		await socket.answer({ id: hello["id"], ok: true, result: { capabilities: ["threads", "threads2"] } });
		expect(states.at(-1)).toBe("open");
		expect(socket.sent.some((frame) => "sub" in frame)).toBe(true);
		wire.close();
	});

	test("refuses a core that rejects the hello: no subscriptions are replayed, and the state says why", async () => {
		const { wire, states, socket, hello } = dial();
		await socket.answer({ id: hello["id"], ok: false, error: "unknown command client.hello" });
		expect(states).not.toContain("open");
		expect(states.at(-1)).toBe("outdated");
		expect(socket.sent.some((frame) => "sub" in frame)).toBe(false);
		wire.close();
	});

	test("refuses a core that answers without threads2", async () => {
		const { wire, states, socket, hello } = dial();
		await socket.answer({ id: hello["id"], ok: true, result: { capabilities: ["threads"] } });
		expect(states).not.toContain("open");
		expect(states.at(-1)).toBe("outdated");
		expect(socket.sent.some((frame) => "sub" in frame)).toBe(false);
		wire.close();
	});

	test("keeps what the hello grants this seat, and forgets it when the socket is dialled again", async () => {
		const { wire, states, socket, hello } = dial();
		expect(wire.can("browserDrive")).toBe(false);
		await socket.answer({ id: hello["id"], ok: true, result: { capabilities: ["threads2", "browserDrive", "browserVisitAnyway"] } });
		expect(wire.can("browserDrive")).toBe(true);
		expect(wire.can("browserVisitAnyway")).toBe(true);
		expect(wire.can("threads3")).toBe(false);

		socket.close();
		// The wire dials again after its first backoff.
		await new Promise((resolve) => setTimeout(resolve, 300));
		const again = FakeSocket.all[1]!;
		again.onopen?.();
		expect(wire.can("browserDrive")).toBe(false);
		const second = again.sent.find((frame) => frame["cmd"] === "client.hello")!;
		await again.answer({ id: second["id"], ok: true, result: { capabilities: ["threads2"] } });
		expect(states.at(-1)).toBe("open");
		expect(wire.can("browserDrive")).toBe(false);
		wire.close();
	});

	test("a socket that drops before the core answers is a dropped connection, not an old core", async () => {
		const { wire, states, socket } = dial();
		socket.close();
		expect(states.at(-1)).toBe("closed");
		wire.close();
	});
});

test("roster catalog patches are retained per subscription and snapshots replace them", async () => {
	const { wire, socket, hello } = dial();
	await socket.answer({ id: hello["id"], ok: true, result: { capabilities: ["threads2", "rosterOptions"] } });
	const rows: Record<string, unknown>[] = [];
	wire.subscribe({ view: "roster" }, {
		snapshot: (items) => rows.push(...items as Record<string, unknown>[]),
		event: (row) => rows.push(row as Record<string, unknown>),
	});
	const sub = socket.sent.at(-1)!["id"];
	const models = [{ id: "m", name: "Model" }];
	const slashCommands = [{ name: "help", description: "Help" }];
	const row = (session: object, extra: object = {}) => ({ persona: { id: "ada" }, session, ...extra });
	await socket.answer({ sub, snapshot: [row({ models, slashCommands }, { activity: "Read" })] });
	await socket.answer({ sub, event: row({ state: "ready" }) });
	expect(rows.at(-1)!["session"]).toEqual({ state: "ready", models, slashCommands });
	expect(rows.at(-1)).not.toHaveProperty("activity");
	await socket.answer({ sub, event: row({ models: [] }) });
	expect(rows.at(-1)!["session"]).toEqual({ models: [], slashCommands });
	await socket.answer({ sub, snapshot: [row({ models: [], slashCommands: [] })] });
	await socket.answer({ sub, event: row({ state: "thinking" }) });
	expect(rows.at(-1)!["session"]).toEqual({ state: "thinking", models: [], slashCommands: [] });
	await socket.answer({ sub, removed: "ada" });
	await socket.answer({ sub, event: row({ models, slashCommands }) });
	expect(rows.at(-1)!["session"]).toEqual({ models, slashCommands });
	wire.close();
});

test("a view sent whole, an inbox, is handed on as the one object it is, each time it comes", async () => {
	const { wire, socket, hello } = dial();
	await socket.answer({ id: hello["id"], ok: true, result: { capabilities: ["threads2"] } });
	const views: unknown[] = [];
	wire.subscribe({ inbox: "juno" }, { snapshot: (view) => views.push(view), event: () => {} });
	const sub = socket.sent.at(-1)!["id"];
	const view = { personaId: "juno", open: [], closed: [], sent: [], unread: 0 };
	await socket.answer({ sub, snapshot: view });
	await socket.answer({ sub, snapshot: { ...view, unread: 2 } });
	expect(views).toEqual([view, { ...view, unread: 2 }]);
	wire.close();
});

describe("what says the window needs a newer core", () => {
	test("only a core's own answer: a hello turned down because the desk is unreachable, or dropped, is a connection that did not come up", async () => {
		for (const error of ["The desk is unreachable. Try again when it reconnects.", "The desk disconnected. This action may have completed; check before trying again."]) {
			FakeSocket.all = [];
			const { wire, states, socket, hello } = dial();
			await socket.answer({ id: hello["id"], ok: false, error });
			expect(states).not.toContain("outdated");
			expect(states.at(-1)).toBe("closed");
			wire.close();
		}
		// A core from before the hello, in its own words.
		FakeSocket.all = [];
		const { wire, states, socket, hello } = dial();
		await socket.answer({ id: hello["id"], ok: false, error: "This room cannot read that command: unknown variant `client.hello`, expected one of `ping`, `room.subscribe`." });
		expect(states.at(-1)).toBe("outdated");
		wire.close();
	});
});

describe("what kind of desk the hello says it is (task-608)", () => {
	test("a server says server, a desktop app says desktop, and nothing said is unknown", async () => {
		for (const kind of ["server", "desktop"] as const) {
			FakeSocket.all = [];
			const { wire, socket } = dial();
			expect(wire.deskKind()).toBeNull();
			await socket.answer({ type: "hello", deskKind: kind, serves: ["agents"], version: "0.53.0" });
			expect(wire.deskKind()).toBe(kind);
			wire.close();
		}
		FakeSocket.all = [];
		const { wire, socket } = dial();
		await socket.answer({ type: "hello", deskKind: "toaster" });
		expect(wire.deskKind()).toBeNull();
		wire.close();
	});

	test("the kind outlives a redial, so the words naming the desk do not flicker while it reconnects", async () => {
		const { wire, socket } = dial();
		await socket.answer({ type: "hello", deskKind: "desktop" });
		socket.close();
		socket.onopen?.();
		expect(wire.serves()).toBeNull();
		expect(wire.deskKind()).toBe("desktop");
		wire.close();
	});
});
