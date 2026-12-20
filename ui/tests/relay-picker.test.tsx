import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Window } from "happy-dom";
import { act } from "react";
import type { Root } from "react-dom/client";
import type { Desk } from "../src/desks";
import { installDom } from "./dom";

// React DOM decides whether there is a DOM when it first loads, for every
// file after this one too: it loads with one in place.
const boot = installDom();
const { DesksSection } = await import("../src/components/DesksSection");
const { ConnectionSection } = await import("../src/components/ConnectionSection");
const { RelayFallback } = await import("../src/components/RelayFallback");
const { replaceDesks, wireFor } = await import("../src/desks");
await boot.teardown();

// The desktop's own core answers at its own wire's `command`; the shell answers at
// Tauri's invoke; a paired server's bridge is a socket the test speaks for.
const local: Desk = { id: "local", name: "This computer", kind: "local", origin: "http://127.0.0.1:2", token: "t" };
const status = { enabled: true, host: "all", endpoint: "https://192.0.2.1:8788", endpoints: ["https://192.0.2.1:8788"], addresses: ["192.0.2.1"], devices: [], error: null, publicUrl: null };
const muskox = { deskId: "muskox", name: "Muskox", url: "https://muskox.example", deskKey: "k" };

class FakeSocket {
	static all: FakeSocket[] = [];
	sent: Record<string, unknown>[] = [];
	onopen: (() => void) | null = null;
	onmessage: ((message: { data: string }) => void) | null = null;
	onclose: (() => void) | null = null;
	onerror: (() => void) | null = null;
	constructor(readonly url: string) { FakeSocket.all.push(this); }
	send(data: string) { this.sent.push(JSON.parse(data) as Record<string, unknown>); }
	close() { this.onclose = null; }
	say(frame: Record<string, unknown>) { this.onmessage?.({ data: JSON.stringify(frame) }); }
}

type Call = { cmd: string; params: Record<string, unknown> };
let calls: Call[];
let shell: Call[];
let relays: (typeof muskox)[];
let chosen: string | null;
let linksRelayOnly: boolean;
let spaceRoute: boolean | undefined;
/** A command the desktop's core refuses, as one that is away does, and how many more times. */
let refuse: string | null;
let refusals: number;
let root: Root | null;
let container: HTMLDivElement;
let dom: Window;
let restores: (() => void)[];
let teardown: () => Promise<void>;
const spied = new WeakSet<object>();

function remoteDesk(id: string, extra: Partial<Desk> = {}): Desk {
	return { id, name: id === "grizzly" ? "Grizzly" : id, kind: "remote", origin: `http://127.0.0.1:${id.length + 10}`, token: "t", state: "open", ...extra };
}
function statusNow() {
	const relay = chosen === null ? null : { deskId: chosen, linksRelayOnly, name: chosen === "muskox" ? "Muskox" : "Grizzly", url: `https://relay.example/${chosen}`, error: null };
	return { ...status, relay, ...(spaceRoute === undefined ? {} : { spaceRoute }) };
}

beforeEach(async () => {
	restores = [];
	({ dom, teardown } = installDom({ WebSocket: FakeSocket }));
	FakeSocket.all = [];
	const schedule = spyOn(globalThis, "setInterval").mockImplementation((() => 0) as unknown as typeof setInterval);
	restores.push(() => schedule.mockRestore());
	calls = [];
	shell = [];
	relays = [];
	chosen = null;
	linksRelayOnly = false;
	spaceRoute = undefined;
	refuse = null;
	refusals = Number.POSITIVE_INFINITY;
	(dom as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
		invoke: async (cmd: string, args: Record<string, unknown>) => {
			shell.push({ cmd, params: args });
			if (cmd === "desk_pair_link") { relays = [...relays, muskox]; return { deskId: muskox.deskId }; }
			if (cmd === "relay_forget") { relays = relays.filter((one) => one.deskId !== args["deskId"]); return null; }
			throw new Error(`Unexpected shell command ${cmd}`);
		},
	};
	// React reads the DOM when it loads, so it loads once the DOM is here (as search.test.tsx does).
	const { createRoot } = await import("react-dom/client");
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});
afterEach(async () => {
	await act(async () => { root?.unmount(); root = null; });
	replaceDesks([]);
	for (const restore of restores.reverse()) restore();
	await teardown();
});

async function settle(action: () => unknown = () => {}) { await act(async () => { await action(); }); }
function core(cmd: string, params: Record<string, unknown>) {
	calls.push({ cmd, params });
	if (cmd === refuse && refusals > 0) {
		refusals -= 1;
		throw new Error("Hotline is not connected.");
	}
	if (cmd === "remote.relays") return relays;
	if (cmd === "remote.relay" && typeof params["linksRelayOnly"] === "boolean") linksRelayOnly = params["linksRelayOnly"];
	if (cmd === "remote.relay") chosen = typeof params["deskId"] === "string" ? params["deskId"] : null;
	if (cmd === "remote.status" || cmd === "remote.relay") return statusNow();
	if (cmd === "desks.links") return [];
	throw new Error(`Unexpected command ${cmd}`);
}
/** The desktop's own core answers on its own connection, which `wire` reaches while it is the active desk. */
async function mount(node = <ConnectionSection />) {
	const own = wireFor(local.id);
	if (!spied.has(own)) {
		spied.add(own);
		const command = spyOn(own, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => core(cmd, params)) as typeof own.command);
		restores.push(() => command.mockRestore());
	}
	await settle(() => root!.render(node));
}
function text() { return container.textContent ?? ""; }
function button(label: string) {
	const found = [...container.querySelectorAll("button")].find((node) => node.textContent === label);
	if (!found) throw new Error(`Missing button ${label}: ${text()}`);
	return found;
}
async function click(label: string) { await settle(() => button(label).click()); }
async function openMenu(label: string) {
	await settle(() => (container.querySelector(`[aria-label="${label}"]`) as HTMLButtonElement).click());
	return [...document.querySelectorAll<HTMLElement>('[role="menuitem"], [role="menuitemradio"]')];
}
/** The server's bridge opens: its hello says what it runs, and the window's hello is taken. */
async function helloFromServer(serves: string[] | undefined) {
	const socket = FakeSocket.all.at(-1)!;
	await settle(() => socket.onopen?.());
	const hello = socket.sent.find((frame) => frame["cmd"] === "client.hello")!;
	await settle(() => {
		socket.say(serves === undefined ? { type: "hello" } : { type: "hello", serves });
		socket.say({ id: hello["id"], ok: true, result: { capabilities: ["threads2"] } });
	});
	return socket;
}

describe("the relay fallback", () => {
	test("a capable paired desk carries connections without changing its grant", async () => {
		replaceDesks([local, remoteDesk("grizzly")]);
		wireFor("grizzly").connect();
		await mount(<RelayFallback />);
		await helloFromServer(["agents", "relay"]);
		const items = await openMenu("Relay to this computer");
		expect(items.map((item) => item.textContent)).toEqual(["None", "GrizzlyDesk"]);
		await settle(() => items[1]!.click());
		expect(calls.at(-1)).toEqual({ cmd: "remote.relay", params: { deskId: "grizzly" } });
		expect(shell).toEqual([]);
		expect(text()).toContain("Grizzly can now carry connections to this computer");
	});

	test("a failed switch keeps the old relay and never says to share a new link", async () => {
		replaceDesks([local]);
		relays = [muskox];
		chosen = "grizzly";
		refuse = "remote.relay";
		await mount(<RelayFallback inviting />);
		expect(text()).toContain("Settings › Space › Add › More options › Link teammates only");
		const items = await openMenu("Relay to this computer");
		await settle(() => items.find((item) => item.textContent?.includes("Muskox"))!.click());
		expect(chosen).toBe("grizzly");
		expect(text()).toContain("Couldn't change the relay");
		expect(text()).not.toContain("To invite from here");
		expect(shell).toEqual([]);
	});

	test("does not offer a desk that only serves agents", async () => {
		replaceDesks([local, remoteDesk("grizzly")]);
		relays = [muskox];
		wireFor("grizzly").connect();
		await mount(<RelayFallback />);
		await helloFromServer(["agents"]);
		const items = await openMenu("Relay to this computer");
		expect(items.map((item) => item.textContent)).toEqual(["None", "MuskoxServer"]);
	});
});

describe("the Relay picker", () => {
	for (const page of ["fallback", "connection"]) {
		test(`${page}: teammate links can require the selected relay and return to automatic`, async () => {
			replaceDesks([local]);
			relays = [muskox];
			chosen = "muskox";
			if (page === "fallback") await mount(<RelayFallback />);
			else await mount();
			for (const only of [true, false]) {
				const choices = await openMenu("Teammate links");
				await settle(() => choices[only ? 1 : 0]!.click());
				expect(calls.at(-1)).toEqual({ cmd: "remote.relay", params: { deskId: "muskox", linksRelayOnly: only } });
				expect(text().includes("Only through Muskox")).toBe(only);
			}
			expect(shell).toEqual([]);
		});
	}
	test("lists paired desks and relay servers together, and labels the relays by how this desktop holds them", async () => {
		replaceDesks([local, remoteDesk("grizzly")]);
		relays = [muskox];
		await mount();
		await settle(() => wireFor("grizzly").connect());
		await helloFromServer(["agents", "relay"]);

		const items = await openMenu("Relay");
		expect(items.map((item) => item.textContent)).toEqual(["None", "Grizzly", "MuskoxRelay"]);
		await settle(() => items[2]!.click());
		expect(calls.at(-1)).toEqual({ cmd: "remote.relay", params: { deskId: "muskox" } });
		expect(text()).toContain("Also through Muskox");
	});

	test("a relay-only server is never a desk in the window", async () => {
		replaceDesks([local, remoteDesk("grizzly")]);
		relays = [muskox];
		await mount(<DesksSection onAddDesk={() => {}} />);
		expect(text()).toContain("Grizzly");
		expect(text()).not.toContain("Muskox");
	});

	const relayLink = `hotline://pair?p=${btoa(JSON.stringify({ role: "relay" })).replace(/=+$/, "")}`;

	test("Connection never spends an owner invitation as a relay", async () => {
		replaceDesks([local]);
		await mount();

		await click("Pair a relay");
		const input = container.querySelector('[aria-label="Relay link"]') as HTMLInputElement;
		const link = `hotline://pair?p=${btoa(JSON.stringify({ role: "owner", kind: "desktop" }))}`;
		await settle(() => {
			Object.getOwnPropertyDescriptor(dom.HTMLInputElement.prototype, "value")!.set!.call(input, link);
			input.dispatchEvent(new window.Event("input", { bubbles: true }));
		});
		await click("Pair");
		expect(shell).toEqual([]);
		expect(text()).toContain("Use a relay link here. Add a desk in Settings › Space.");
	});

	test("Add a relay pairs from the relay link and stands in on it", async () => {
		replaceDesks([local]);
		await mount();

		expect(container.querySelector('[aria-label="Relay"]')).toBeNull();
		// Pairing one is a page under Connection; done, it comes back to Connection.
		await settle(() => [...container.querySelectorAll<HTMLButtonElement>(".set-group-head .set-key")].find((node) => node.textContent?.includes("Pair a relay"))!.click());
		expect(text()).toContain("hotline pair --relay --link");
		const input = container.querySelector('[aria-label="Relay link"]') as HTMLInputElement;
		await settle(() => {
			Object.getOwnPropertyDescriptor(dom.HTMLInputElement.prototype, "value")!.set!.call(input, relayLink);
			input.dispatchEvent(new window.Event("input", { bubbles: true }));
		});
		await click("Pair");
		expect(shell).toEqual([{ cmd: "desk_pair_link", params: { link: relayLink } }]);
		expect(calls.at(-1)).toEqual({ cmd: "remote.relay", params: { deskId: "muskox" } });
		expect(text()).toContain("Also through Muskox");
	});

	test("a relay paired but refused as the relay still lists the paired one, and its page says so", async () => {
		replaceDesks([local]);
		await mount();

		await settle(() => [...container.querySelectorAll<HTMLButtonElement>(".set-group-head .set-key")].find((node) => node.textContent?.includes("Pair a relay"))!.click());
		const input = container.querySelector('[aria-label="Relay link"]') as HTMLInputElement;
		await settle(() => {
			Object.getOwnPropertyDescriptor(dom.HTMLInputElement.prototype, "value")!.set!.call(input, relayLink);
			input.dispatchEvent(new window.Event("input", { bubbles: true }));
		});
		refuse = "remote.relay";
		await click("Pair");
		expect(shell).toEqual([{ cmd: "desk_pair_link", params: { link: relayLink } }]);
		// The shell paired it; the core would not stand in on it. The page stays and says so.
		expect(container.querySelector(".set-title")?.textContent).toBe("Pair a relay");
		expect(container.querySelector(".refusal-message")?.textContent).toBe("Couldn't pair the relay");
		await settle(() => container.querySelector<HTMLButtonElement>(".set-back")!.click());
		// Read again after the refusal: the paired relay is listed, to forget or pick.
		expect(text()).toContain("MuskoxRelay only");
		expect(chosen).toBeNull();
	});

	test("a relay forgotten whose list then fails to come back is read again, so it is not still listed", async () => {
		replaceDesks([local]);
		relays = [muskox];
		await mount();

		refuse = "remote.relays";
		refusals = 1;
		await click("Forget");
		await settle(() => container.querySelector<HTMLButtonElement>(".set-confirm .set-danger")!.click());
		expect(shell).toEqual([{ cmd: "relay_forget", params: { deskId: "muskox" } }]);
		expect(container.querySelector(".refusal-message")?.textContent).toBe("Couldn't forget the relay");
		expect(text()).not.toContain("Muskox");
	});

	test("forgetting the chosen relay first stops standing in on it", async () => {
		replaceDesks([local]);
		relays = [muskox];
		chosen = "muskox";
		await mount();

		// Forget is asked again in place before it goes.
		await click("Forget");
		await settle(() => container.querySelector<HTMLButtonElement>(".set-confirm .set-danger")!.click());
		const relayCall = calls.findIndex((call) => call.cmd === "remote.relay");
		expect(calls[relayCall]).toEqual({ cmd: "remote.relay", params: {} });
		expect(shell).toEqual([{ cmd: "relay_forget", params: { deskId: "muskox" } }]);
		expect(chosen).toBeNull();
		expect(text()).not.toContain("Muskox");
	});
	test("classic Relay fallback and Pair a relay are hidden when a Space Relay is active", async () => {
		replaceDesks([local, remoteDesk("grizzly")]);
		relays = [muskox];
		spaceRoute = false;
		await mount();
		expect(text()).toContain("Space Relay");
		expect(text()).toContain("Managed in Space");
		expect(container.querySelector('[aria-label="Relay"]')).toBeNull();
		expect(text()).not.toContain("Relay through");
		expect(text()).not.toContain("Pair a relay");
		expect(text()).not.toContain("Use as relay");
	});
});
