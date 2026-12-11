import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import { installDom } from "./dom";

/*
 * The shell's bridge to a remote desk always opens: it is on this computer.
 * A window that counted the open as a connection started its waits over each
 * time, and a socket whose hello was turned down was dialled again a quarter
 * of a second later, for as long as the desk was gone (owner, 2026-12-08).
 * The waits start over only once the desk has answered the hello.
 */

class FakeSocket {
	static all: FakeSocket[] = [];
	static readonly OPEN = 1;
	readyState = 0;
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
		const closed = this.onclose;
		this.onclose = null;
		this.readyState = 3;
		closed?.();
	}
	open() {
		this.readyState = 1;
		this.onopen?.();
	}
	say(frame: Record<string, unknown>) {
		this.onmessage?.({ data: JSON.stringify(frame) });
	}
}

let teardown: () => Promise<void>;
let waits: number[];
let later: (() => void)[];
let restores: (() => void)[];

beforeEach(() => {
	({ teardown } = installDom({ WebSocket: FakeSocket }));
	FakeSocket.all = [];
	waits = [];
	later = [];
	const wait = spyOn(globalThis, "setTimeout").mockImplementation(((fn: () => void, ms: number) => {
		waits.push(ms);
		later.push(fn);
		return later.length;
	}) as unknown as typeof setTimeout);
	restores = [() => wait.mockRestore()];
});

afterEach(async () => {
	for (const restore of restores.reverse()) restore();
	await teardown();
});

const flush = () => new Promise<void>((done) => queueMicrotask(done));

test("a socket that opens but whose hello is turned down waits longer each time, until a hello is answered", async () => {
	const { Wire } = await import("../src/wire");
	const wire = new Wire({ origin: "http://127.0.0.1:9", token: "t" });
	const states: string[] = [];
	wire.onConnection((state) => states.push(state));
	wire.connect();
	for (let round = 0; round < 7; round++) {
		const socket = FakeSocket.all.at(-1)!;
		socket.open();
		const hello = socket.sent.find((frame) => frame["cmd"] === "client.hello")!;
		socket.say({ id: hello["id"], ok: false, error: "The desk is unreachable. Try again when it reconnects." });
		await flush();
		await flush();
		later.shift()!();
	}
	expect(waits).toEqual([250, 500, 1_000, 2_000, 4_000, 8_000, 8_000]);
	expect(FakeSocket.all).toHaveLength(8);

	// Answered, the next drop starts the waits over.
	const socket = FakeSocket.all.at(-1)!;
	socket.open();
	const hello = socket.sent.find((frame) => frame["cmd"] === "client.hello")!;
	socket.say({ id: hello["id"], ok: true, result: { capabilities: ["threads2"] } });
	await flush();
	await flush();
	expect(states.at(-1)).toBe("open");
	socket.close();
	expect(waits.at(-1)).toBe(250);
	wire.close();
});

test("a core that said it is too old is asked again in five minutes, not eight seconds", async () => {
	const { Wire } = await import("../src/wire");
	const wire = new Wire({ origin: "http://127.0.0.1:9", token: "t" });
	wire.connect();
	for (let round = 0; round < 3; round++) {
		const socket = FakeSocket.all.at(-1)!;
		socket.open();
		const hello = socket.sent.find((frame) => frame["cmd"] === "client.hello")!;
		socket.say({ id: hello["id"], ok: true, result: { capabilities: ["threads"] } });
		await flush();
		await flush();
		later.shift()!();
	}
	expect(waits).toEqual([300_000, 300_000, 300_000]);
	wire.close();
});

test("a desk that no longer pairs with this computer is never dialled, and one paired again is", async () => {
	const { wireFor, replaceDesks, LOCAL_DESK } = await import("../src/desks");
	const remote = (state: "open" | "revoked", token = "g") => ({ id: "grizzly", name: "grizzly", kind: "remote" as const, origin: "http://127.0.0.1:2", token, state });
	const local = { id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "http://127.0.0.1:1", token: "t" };
	replaceDesks([local, remote("revoked")]);
	wireFor("grizzly").connect();
	expect(FakeSocket.all.filter((one) => one.url.includes(":2/"))).toHaveLength(0);
	// Open while dialled, then unpaired: its connection closes for good.
	replaceDesks([local, remote("open", "g2")]);
	const open = wireFor("grizzly");
	open.connect();
	expect(FakeSocket.all.filter((one) => one.url.includes(":2/"))).toHaveLength(1);
	replaceDesks([local, remote("revoked", "g2")]);
	expect(wireFor("grizzly")).not.toBe(open);
	wireFor("grizzly").connect();
	FakeSocket.all.at(-1)!.close();
	expect(later).toHaveLength(0);
	expect(FakeSocket.all.filter((one) => one.url.includes(":2/"))).toHaveLength(1);
	replaceDesks([]);
});
