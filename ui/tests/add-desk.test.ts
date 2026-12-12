import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import type { Window } from "happy-dom";
import { act, createElement } from "react";
import type { Root } from "react-dom/client";
import { activeDeskId, allDesks, replaceDesks, setActiveDesk, type Desk } from "../src/desks";
import { wire } from "../src/wire";
import { installDom } from "./dom";
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { AddDesk, sshTarget } = await import("../src/components/AddDesk");

describe("an SSH target", () => {
	test("is user@host or a config host", () => {
		expect(sshTarget("ada@studio.example")).toBe(true);
		expect(sshTarget("studio")).toBe(true);
	});

	test("never starts with a dash, has no spaces and is not empty, as the shell requires", () => {
		expect(sshTarget("-oProxyCommand=evil")).toBe(false);
		expect(sshTarget("-p")).toBe(false);
		expect(sshTarget("ada@studio example")).toBe(false);
		expect(sshTarget("")).toBe(false);
	});
});

// Each desk's core is a socket the real Wire dials; the shell answers at Tauri's invoke.
const local: Desk = { id: "local", name: "This computer", kind: "local", origin: "http://127.0.0.1:2", token: "t" };
const grizzly: Desk = { id: "grizzly", name: "Grizzly", kind: "remote", origin: "http://127.0.0.1:3", token: "t", state: "open" };
const muskox = { deskId: "muskox", name: "Muskox", url: "https://muskox.example", deskKey: "k" };
const status = { enabled: true, host: "all", endpoint: null, endpoints: [], addresses: [], devices: [], error: null, publicUrl: null };

type Call = { cmd: string; params: Record<string, unknown> };
let relays: (typeof muskox)[];
let chosen: string | null;
let linkFailure: string | undefined;
let paired: { id: string; relay: boolean; code?: string; refused?: string };
/** How often the page went back to Desks, and the desks it handed on to open. */
let back: number;
let opened: string[];

/** A core that answers every command at once: the local one holds this computer's relays, a server's says nothing of them. */
class FakeSocket {
	static readonly OPEN = 1;
	static all: FakeSocket[] = [];
	readyState = 1;
	calls: Call[] = [];
	onopen: (() => void) | null = null;
	onmessage: ((message: { data: string }) => void) | null = null;
	onclose: (() => void) | null = null;
	onerror: (() => void) | null = null;
	constructor(readonly url: string) { FakeSocket.all.push(this); }
	send(data: string) {
		const { id, cmd, params } = JSON.parse(data) as { id: number; cmd?: string; params: Record<string, unknown> };
		if (cmd === undefined) return;
		this.calls.push({ cmd, params });
		const answer = (result: unknown) => queueMicrotask(() => this.onmessage?.({ data: JSON.stringify({ id, ok: true, result }) }));
		if (cmd === "client.hello") return answer({ capabilities: ["threads2"] });
		if (!this.url.startsWith(`${local.origin}/`)) return queueMicrotask(() => this.onmessage?.({ data: JSON.stringify({ id, ok: false, error: `${cmd} is this computer's` }) }));
		if (cmd === "remote.relays") return answer(relays);
		if (cmd === "desks.link_with" && linkFailure) return queueMicrotask(() => this.onmessage?.({ data: JSON.stringify({ id, ok: false, error: linkFailure }) }));
		if (cmd === "desks.link_with") return answer({ deskId: "grizzly", name: "Grizzly", code: "123456" });
		if (cmd === "remote.relay") chosen = typeof params["deskId"] === "string" ? params["deskId"] : null;
		answer({ ...status, relay: chosen === null ? null : { deskId: chosen, name: chosen, url: "https://relay.example", error: null } });
	}
	close() { this.readyState = 3; }
}
/** Scroll measures its content; nothing here lays out. */
class NoResize { observe() {} disconnect() {} }
function core(desk: Desk) { return FakeSocket.all.find((socket) => socket.url.startsWith(`${desk.origin}/`))!; }

let root: Root | null;
let container: HTMLDivElement;
let dom: Window;
let teardown: () => Promise<void>;

beforeEach(async () => {
	({ dom, teardown } = installDom({ WebSocket: FakeSocket, ResizeObserver: NoResize }));
	FakeSocket.all = [];
	relays = [];
	chosen = null;
	linkFailure = undefined;
	back = 0;
	opened = [];
	(dom as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
		invoke: async (cmd: string) => {
			if (cmd !== "desk_pair_link") throw new Error(`Unexpected shell command ${cmd}`);
			// The shell refuses before the invitation is spent, as for a desk on 0.52 or older.
			if (paired.refused !== undefined) throw paired.refused;
			// The shell keeps a relay in relays.json; a desk joins the list it sends.
			if (paired.relay) relays = [...relays, muskox];
			else replaceDesks([...allDesks(), grizzly]);
			// A relay's or an old desk's invitation has no code to confirm.
			return paired.code === undefined ? { deskId: paired.id } : { deskId: paired.id, code: paired.code };
		},
	};
	const { createRoot } = await import("react-dom/client");
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});
afterEach(async () => {
	await act(async () => { root?.unmount(); root = null; });
	replaceDesks([]);
	await teardown();
});

/** Add a desk, as Settings › Desks draws it. */
function page() {
	return createElement(AddDesk, { back: { label: "Desks", onBack: () => back++ }, onOpen: (deskId: string) => opened.push(deskId) });
}

/** Opens a window on `desks`, every desk's core connected, then pastes `link` into Add a desk and pairs. */
async function pairFrom(desks: Desk[], link: string) {
	await pasteInto(desks, link, "#desk-link", "Pair");
}
/** The same, on the default route that links this computer's desk with another. */
async function linkFrom(desks: Desk[], link: string) {
	await pasteInto(desks, link, "#desk-invitation", "Link");
}
async function pasteInto(desks: Desk[], link: string, field: string, key: string) {
	replaceDesks(desks);
	wire.connect();
	for (const socket of FakeSocket.all) socket.onopen?.();
	await act(async () => { root!.render(page()); });
	if (key === "Pair") await click("Open a desk here");
	const input = container.querySelector(field) as HTMLInputElement;
	// One line, as Pair a relay's: a long link scrolls in it rather than wrapping.
	expect(input.tagName).toBe("INPUT");
	await act(async () => {
		Object.getOwnPropertyDescriptor(dom.HTMLInputElement.prototype, "value")!.set!.call(input, link);
		input.dispatchEvent(new window.Event("input", { bubbles: true }));
	});
	await click(key);
}
/** Presses a key, or picks a choice, by its words. */
async function click(label: string) {
	const found =
		[...container.querySelectorAll("button")].find((node) => node.textContent === label) ??
		[...container.querySelectorAll("label")].find((node) => node.querySelector(".set-row-name")?.textContent === label)?.querySelector("input");
	if (found === undefined || found === null) throw new Error(`No ${label} here`);
	await act(async () => {
		found.click();
		for (let turn = 0; turn < 10; turn++) await new Promise((resolve) => setTimeout(resolve, 0));
	});
}
function said() { return container.querySelector('[role="status"]')?.textContent ?? null; }

describe("Add a desk", () => {
	test("is a desk, not a server: the link tab says where a server and a desktop app each make one, SSH says it is a server's", async () => {
		replaceDesks([local]);
		await act(async () => { root!.render(page()); });
		expect(container.querySelector("h2")?.textContent).toBe("Add a desk");
		expect(container.querySelector(".set-back")?.textContent).toBe("Desks");
		expect(container.textContent).toContain("Link desksJoin one Space and share teammate lists");
		expect(container.textContent).toContain("joins the other desk’s Space");
		expect(container.textContent).toContain("From Settings › Remote › Link a deskWorks once, for two minutes");
		await click("Open a desk here");
		const words = container.textContent ?? "";
		expect(words).toContain("On the other desk");
		expect(words).not.toContain("joins the other desk’s Space");
		expect(words).toContain("On a server: hotline pair --desktop --link");
		expect(words).toContain("On a desktop app: Settings › Remote › Pair a desktop");
		expect(words).toContain("Works once, for two minutes");
		expect(words).not.toMatch(/the server|running on a server/i);
		await click("Pair over SSH");
		expect(container.textContent).toContain("Servers with SSH access");
		expect(container.querySelector("#desk-ssh")).not.toBeNull();
	});

	test("Cancel goes back to Desks, as its way back does", async () => {
		replaceDesks([local]);
		await act(async () => { root!.render(page()); });
		await click("Cancel");
		expect(back).toBe(1);
		await act(async () => (container.querySelector(".set-back") as HTMLButtonElement).click());
		expect(back).toBe(2);
	});

	test("a relay link says it added a relay, chooses it when none is chosen, and never lists a desk", async () => {
		paired = { id: "muskox", relay: true };
		await pairFrom([local], "hotline://pair?p=relay");
		expect(said()).toBe("Added Muskox as a relay. Desks and phones can try it after a direct connection fails.");
		expect(core(local).calls.at(-1)).toEqual({ cmd: "remote.relay", params: { deskId: "muskox" } });
		expect(allDesks().map((desk) => desk.id)).toEqual(["local"]);
		expect(activeDeskId()).toBe("local");
		expect(back + opened.length).toBe(0);
	});

	test("a relay link while a relay is chosen leaves the choice and points to where to change it, asking this computer from a server's desk", async () => {
		paired = { id: "muskox", relay: true };
		chosen = "grizzly";
		replaceDesks([local, grizzly]);
		setActiveDesk("grizzly");
		await pairFrom([local, grizzly], "hotline://pair?p=relay");
		expect(said()).toBe("Added Muskox as a relay. Choose it under Settings › Remote › Network.");
		expect(chosen).toBe("grizzly");
		expect(core(local).calls.some((call) => call.cmd === "remote.relay")).toBe(false);
		expect(core(grizzly).calls.map((call) => call.cmd)).toEqual(["client.hello"]);
		expect(activeDeskId()).toBe("grizzly");
		expect(back + opened.length).toBe(0);
	});

	test("a desk link hands the new desk on to open, as before", async () => {
		paired = { id: "grizzly", relay: false };
		await pairFrom([local], "hotline://pair?p=desk");
		expect(said()).toBeNull();
		expect(opened).toEqual(["grizzly"]);
		expect(back).toBe(0);
		expect(core(local).calls.some((call) => call.cmd === "remote.relay")).toBe(false);
	});
});

describe("Add a desk", () => {
	test("a desktop invitation shows its code until Done, then hands the desk on to open", async () => {
		paired = { id: "grizzly", relay: false, code: "482913" };
		await pairFrom([local], "hotline://pair?p=desktop");
		expect(container.textContent).toContain("482 913");
		expect(container.textContent).toContain("Confirm on the other desk");
		expect(opened).toEqual([]);
		await click("Done");
		expect(opened).toEqual(["grizzly"]);
		expect(back).toBe(0);
	});

	/* The version floor (task-606): the shell refuses an invitation from a desk on 0.52 or older before it
	 * is spent, in a few plain words; nothing is added and the window stays where it was. */
	test("an older desk's invitation is refused in a few words, and nothing is added", async () => {
		paired = { id: "grizzly", relay: false, refused: "Update that desk first." };
		await pairFrom([local], "hotline://pair?p=old");
		expect(container.querySelector(".refusal-message")?.textContent).toBe("Update that desk first.");
		// Said under the field it is about, above the keys.
		const refusal = container.querySelector(".refusal")!;
		expect(refusal.closest(".set-group")?.querySelector("#desk-link")).not.toBeNull();
		expect(refusal.compareDocumentPosition(container.querySelector(".set-form-foot")!) & 4).toBe(4);
		expect(container.textContent).not.toMatch(/the server/i);
		expect(allDesks().map((desk) => desk.id)).toEqual(["local"]);
		expect(activeDeskId()).toBe("local");
		expect(back + opened.length).toBe(0);
	});

	test("a transport failure offers a relay for a fresh invitation, without claiming the failed one again", async () => {
		linkFailure = "The desk is unreachable.";
		relays = [muskox];
		await linkFrom([local], "hotline://pair?p=desk");
		expect(container.textContent).toContain("paste a new link here");
		expect(chosen).toBeNull();
		await click("None");
		const item = [...document.querySelectorAll<HTMLElement>('[role="menuitem"], [role="menuitemradio"]')].find((entry) => entry.textContent?.includes("Muskox"));
		expect(item).toBeDefined();
		await act(async () => item!.click());
		expect(chosen).toBe("muskox");
		expect(container.textContent).toContain("Paste that link on the other desk");
		expect(core(local).calls.filter((call) => call.cmd.startsWith("desks."))).toEqual([{ cmd: "desks.link_with", params: { link: "hotline://pair?p=desk" } }]);
		expect(opened).toEqual([]);
	});

	test("an identity failure does not suggest changing the route", async () => {
		linkFailure = "The desk identity did not match its pinned key.";
		await linkFrom([local], "hotline://pair?p=desk");
		expect(said()).toBe(linkFailure);
		expect(container.textContent).not.toContain("Try a relay");
		expect(core(local).calls.some((call) => call.cmd.startsWith("remote."))).toBe(false);
	});

	test("linking is the default and asks this computer's desk, which shows the code", async () => {
		await linkFrom([local], "hotline://pair?p=desk");
		expect(core(local).calls.filter((call) => call.cmd === "desks.link_with")).toEqual([{ cmd: "desks.link_with", params: { link: "hotline://pair?p=desk" } }]);
		expect(container.textContent).toContain("123 456");
		expect(container.textContent).toContain("joins the other desk’s Space");
		expect(activeDeskId()).toBe("local");
		expect(allDesks().map((desk) => desk.id)).toEqual(["local"]);
		// A link opens no desk here: Done is back to Desks.
		await click("Done");
		expect(opened).toEqual([]);
		expect(back).toBe(1);
	});
});
