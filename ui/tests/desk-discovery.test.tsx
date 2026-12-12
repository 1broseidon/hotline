import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import { act } from "react";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

// React DOM decides whether there is a DOM when it first loads: it loads with one in place.
const boot = installDom();
const { createRoot } = await import("react-dom/client");
const { AddDesk } = await import("../src/components/AddDesk");
const { wire } = await import("../src/wire");
await boot.teardown();

/*
 * Add a desk's Link desks route with same-network discovery (task-606,
 * discovery D.2-D.4), driven at its wire boundary: no desk, no network, no
 * real clock.
 */
type Call = { cmd: string; params: Record<string, unknown> };
let calls: Call[];
let respond: (call: Call) => unknown;
let intervals: Map<number, () => void>;
let granted: string[];
let backs: number;
let root: Root | null;
let container: HTMLDivElement;
let restores: (() => void)[];
let teardown: () => Promise<void>;

const grizzly = { name: "Grizzly", key: "k".repeat(43), commit: "c".repeat(43), at: ["https://192.168.1.9:8788"], generation: 53 };
const studio = { name: "Studio", key: "s".repeat(43), commit: "d".repeat(43), at: ["https://192.168.1.12:8788"], generation: 53 };

beforeEach(() => {
	restores = [];
	({ teardown } = installDom());
	intervals = new Map();
	let timerId = 0;
	const schedule = spyOn(globalThis, "setInterval").mockImplementation(((callback: () => void) => {
		const id = ++timerId;
		intervals.set(id, callback);
		return id;
	}) as typeof setInterval);
	const clear = spyOn(globalThis, "clearInterval").mockImplementation((id) => {
		intervals.delete(Number(id));
	});
	restores.push(
		() => schedule.mockRestore(),
		() => clear.mockRestore(),
	);
	calls = [];
	respond = ({ cmd, params }) => {
		if (cmd === "desks.discover") return { id: "look", desks: [], listening: params["stop"] !== true };
		throw new Error(`Unexpected command ${cmd}`);
	};
	const command = spyOn(wire, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
		const call = { cmd, params };
		calls.push(call);
		return respond(call);
	}) as typeof wire.command);
	restores.push(() => command.mockRestore());
	granted = ["deskLinks", "deskInvitations", "deskDiscovery"];
	const can = spyOn(wire, "can").mockImplementation((name: string) => granted.includes(name));
	restores.push(() => can.mockRestore());
	backs = 0;
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});
afterEach(async () => {
	await unmount();
	for (const restore of restores.reverse()) restore();
	await teardown();
});

async function mount() {
	await act(async () => {
		root!.render(<AddDesk back={{ label: "Desks", onBack: () => backs++ }} onOpen={() => undefined} />);
	});
}
async function unmount() {
	await act(async () => {
		root?.unmount();
		root = null;
	});
}
/** One read of every running timer, as a second passing does. */
async function tick() {
	await act(async () => {
		for (const [id, callback] of [...intervals]) if (intervals.has(id)) callback();
	});
	await act(async () => undefined);
}
function text() {
	return container.textContent ?? "";
}
function button(label: string) {
	const found = [...container.querySelectorAll("button")].find((node) => node.textContent?.startsWith(label));
	if (!found) throw new Error(`Missing button ${label}: ${text()}`);
	return found;
}
async function click(label: string) {
	await act(async () => button(label).click());
	await act(async () => undefined);
}
function sent(cmd: string) {
	return calls.filter((call) => call.cmd === cmd).map((call) => call.params);
}

describe("discovered desks on Add a desk", () => {
	test("no_discovered_group_and_no_spinner_when_nothing_is_found", async () => {
		// What the page is with no discovery at all.
		granted = ["deskLinks", "deskInvitations"];
		await mount();
		const without = container.innerHTML;
		expect(sent("desks.discover")).toEqual([]);
		await unmount();
		// With it, and nothing found for the whole look: the same page, to the element.
		granted = ["deskLinks", "deskInvitations", "deskDiscovery"];
		root = createRoot(container);
		await mount();
		for (let second = 0; second < 5; second++) await tick();
		expect(container.innerHTML).toBe(without);
		expect(text()).not.toContain("Discovered");
		expect(text()).not.toMatch(/look|search|find/i);
		expect(container.querySelector('[role="progressbar"], .spinner, [aria-busy="true"]')).toBeNull();
		// One look, read and never asked again; closing the page ends it.
		expect(sent("desks.discover")[0]).toEqual({});
		expect(sent("desks.discover").filter((params) => Object.keys(params).length === 0)).toHaveLength(1);
		await unmount();
		expect(sent("desks.discover").at(-1)).toEqual({ id: "look", stop: true });
	});

	test("the look ends when the page leaves Link desks and the desk stops listening", async () => {
		let listening = true;
		respond = ({ cmd, params }) => {
			if (cmd === "desks.discover") return { id: "look", desks: [], listening: listening && params["stop"] !== true };
			throw new Error(`Unexpected command ${cmd}`);
		};
		await mount();
		await tick();
		await act(async () => (container.querySelectorAll<HTMLInputElement>('input[type="radio"]')[1] as HTMLInputElement).click());
		expect(sent("desks.discover").at(-1)).toEqual({ id: "look", stop: true });
		await act(async () => (container.querySelectorAll<HTMLInputElement>('input[type="radio"]')[0] as HTMLInputElement).click());
		listening = false;
		await tick();
		const reads = sent("desks.discover").length;
		await tick();
		await tick();
		expect(sent("desks.discover")).toHaveLength(reads);
	});

	test("a_discovered_desk_shows_the_code_to_type_there", async () => {
		respond = ({ cmd, params }) => {
			if (cmd === "desks.discover") return { id: "look", desks: [grizzly, studio], listening: params["stop"] !== true };
			if (cmd === "desks.link_found") return { deskId: "grizzly-id", name: "Grizzly", code: "482913" };
			if (cmd === "desks.link_settle") return params["yes"] === undefined ? { taken: false } : null;
			throw new Error(`Unexpected command ${cmd}`);
		};
		await mount();
		await tick();
		expect(text()).toContain("Discovered");
		// One line a desk: its name, nothing repeated under it.
		const rows = [...container.querySelectorAll(".set-open")].map((row) => row.textContent);
		expect(rows).toEqual(["Grizzly", "Studio"]);
		expect(text()).not.toContain("On this network");
		// Paste stays, as the fallback, with where the link comes from.
		expect(text()).toContain("Or paste a link");
		expect(text()).not.toContain("On the other desk");
		expect(text()).toContain("From Settings › Remote › Link a desk");
		await click("Grizzly");
		expect(sent("desks.link_found")).toEqual([{ desk: grizzly }]);
		expect(text()).toContain("482 913");
		expect(text()).toContain("Type it on Grizzly");
		expect(text()).not.toContain("Discovered");
	});

	test("a found desk that cannot be verified says so and stays on the page", async () => {
		respond = ({ cmd, params }) => {
			if (cmd === "desks.discover") return { id: "look", desks: [grizzly], listening: params["stop"] !== true };
			if (cmd === "desks.link_found") throw new Error("Couldn't verify that desk");
			throw new Error(`Unexpected command ${cmd}`);
		};
		await mount();
		await tick();
		await click("Grizzly");
		// Said under the Discovered list, by the desk's name, not under the paste.
		const said = container.querySelector('[aria-label="Discovered"] .refusal');
		expect(said?.textContent).toContain("Couldn't verify Grizzly");
		expect(text()).not.toContain("Try a relay");
		expect(container.querySelector('[aria-label="Or paste a link"] .refusal')).toBeNull();
		expect(text()).not.toContain("Type it on");
	});

	test("when a nearby desk is silent, ask for a fresh link instead of forwarding a discovery claim", async () => {
		respond = ({ cmd, params }) => {
			if (cmd === "desks.discover") return { id: "look", desks: [grizzly], listening: params["stop"] !== true };
			if (cmd === "desks.link_found") throw new Error("The desk did not answer within ten seconds.");
			throw new Error(`Unexpected command ${cmd}`);
		};
		await mount();
		await tick();
		await click("Grizzly");
		expect(text()).toContain("Try a relay");
		expect(text()).toContain("paste a new link here");
		expect(sent("desks.link_found")).toEqual([{ desk: grizzly }]);
		expect(sent("desks.link_with")).toEqual([]);
	});

	test("done_waits_for_the_other_desk", async () => {
		let taken = false;
		respond = ({ cmd, params }) => {
			if (cmd === "desks.discover") return { id: "look", desks: [grizzly], listening: params["stop"] !== true };
			if (cmd === "desks.link_found") return { deskId: "grizzly-id", name: "Grizzly", code: "482913" };
			if (cmd === "desks.link_settle") return params["yes"] === undefined ? { taken } : null;
			throw new Error(`Unexpected command ${cmd}`);
		};
		await mount();
		await tick();
		await click("Grizzly");
		expect(button("Done").disabled).toBe(true);
		await tick();
		expect(button("Done").disabled).toBe(true);
		expect(text()).toContain("Type it on Grizzly");
		expect(document.querySelector(".set-code")?.hasAttribute("data-spent")).toBe(false);
		taken = true;
		await tick();
		expect(button("Done").disabled).toBe(false);
		expect(text()).toContain("Grizzly took the code");
		// The spent code steps back for the name and Done.
		expect(document.querySelector(".set-code")?.hasAttribute("data-spent")).toBe(true);
		expect(text()).not.toContain("Type it on");
		await click("Done");
		expect(sent("desks.link_settle").filter((params) => params["yes"] !== undefined)).toEqual([{ deskId: "grizzly-id", yes: true }]);
		expect(backs).toBe(1);
		// Answered: leaving says no more.
		await unmount();
		expect(sent("desks.link_settle").filter((params) => params["yes"] === false)).toEqual([]);
	});

	test("cancel or leaving the page deletes a found link", async () => {
		respond = ({ cmd, params }) => {
			if (cmd === "desks.discover") return { id: "look", desks: [grizzly], listening: params["stop"] !== true };
			if (cmd === "desks.link_found") return { deskId: "grizzly-id", name: "Grizzly", code: "482913" };
			if (cmd === "desks.link_settle") return params["yes"] === undefined ? { taken: true } : null;
			throw new Error(`Unexpected command ${cmd}`);
		};
		await mount();
		await tick();
		await click("Grizzly");
		await click("Cancel");
		expect(sent("desks.link_settle").filter((params) => params["yes"] !== undefined)).toEqual([{ deskId: "grizzly-id", yes: false }]);
		expect(backs).toBe(1);
		await unmount();
		root = createRoot(container);
		calls = [];
		await mount();
		await tick();
		await click("Grizzly");
		await unmount();
		expect(sent("desks.link_settle").filter((params) => params["yes"] !== undefined)).toEqual([{ deskId: "grizzly-id", yes: false }]);
	});
});
