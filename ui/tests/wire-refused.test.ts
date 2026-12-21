import { afterEach, beforeEach, expect, test } from "bun:test";
import { Refused, Wire } from "../src/wire";

/*
 * A refusal's `code` reaches the caller beside its sentence, so the window
 * shows a rule's sentence by its code and never matches the words.
 */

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
	async open() {
		this.onopen?.();
		const hello = this.sent.find((frame) => frame["cmd"] === "client.hello")!;
		await this.answer({ id: hello["id"], ok: true, result: { capabilities: ["threads2"] } });
	}
	last(cmd: string) {
		return this.sent.findLast((frame) => frame["cmd"] === cmd)!;
	}
}

const real = globalThis.WebSocket;
beforeEach(() => {
	FakeSocket.all = [];
	(globalThis as { WebSocket: unknown }).WebSocket = FakeSocket;
	(globalThis as { window?: unknown }).window ??= {};
});
afterEach(() => {
	(globalThis as { WebSocket: unknown }).WebSocket = real;
});

async function refusal(frame: Record<string, unknown>): Promise<unknown> {
	const wire = new Wire({ origin: "ws://desk", token: "t" });
	wire.connect();
	const socket = FakeSocket.all[0]!;
	await socket.open();
	const asked = wire.command("settings.update", { patch: { inboxKeepDays: 1 } }).catch((error: unknown) => error);
	await socket.answer({ id: socket.last("settings.update")["id"], ok: false, ...frame });
	const error = await asked;
	wire.close();
	return error;
}

test("a refusal by one of the desk's rules carries its code beside its sentence", async () => {
	const error = await refusal({ error: "Change this on a desktop.", code: "rule" });
	expect(error).toBeInstanceOf(Refused);
	expect(error).toBeInstanceOf(Error);
	expect((error as Refused).code).toBe("rule");
	expect((error as Refused).message).toBe("Change this on a desktop.");
});

test("a refusal with no code is still a refusal, with no code", async () => {
	const error = await refusal({ error: "The room could not be written." });
	expect(error).toBeInstanceOf(Refused);
	expect((error as Refused).code).toBeUndefined();
	expect((error as Refused).message).toBe("The room could not be written.");
});
