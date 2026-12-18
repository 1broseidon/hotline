import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import { act } from "react";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

// React DOM decides whether there is a DOM when it first loads: it loads with one in place.
const boot = installDom();
const { createRoot } = await import("react-dom/client");
const { AddDesk } = await import("../src/components/AddDesk");
const { replaceDesks, wireFor, setActiveDesk } = await import("../src/desks");
await boot.teardown();

/*
 * Add a desk with same-network discovery (task-606,
 * discovery D.2-D.4), driven at its wire boundary: no desk, no network, no
 * real clock.
 */
type Call = { cmd: string; params: Record<string, unknown> };
let calls: Call[];
let respond: (call: Call) => unknown;
let intervals: Map<number, () => void>;
let granted: string[];
let backs: number;
let opened: string[];
let root: Root | null;
let container: HTMLDivElement;
let restores: (() => void)[];
let teardown: () => Promise<void>;

const grizzly = { name: "Grizzly", key: "k".repeat(43), commit: "c".repeat(43), at: ["https://192.168.1.9:8788"], generation: 53 };
const claim = { deskId: "grizzly-id", key: grizzly.key, claimId: "the-first-claim" };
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
	replaceDesks([
		{ id: "local", name: "This computer", kind: "local", origin: "http://127.0.0.1:2", token: "t" },
		{ id: "other", name: "Another desk", kind: "remote", origin: "http://127.0.0.1:3", token: "t", state: "open" },
	]);
	setActiveDesk("other");
	const wire = wireFor("local");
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
	opened = [];
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});
afterEach(async () => {
	await unmount();
	for (const restore of restores.reverse()) restore();
	replaceDesks([]);
	await teardown();
});

async function mount(finish?: { deskId: string; name: string }) {
	await act(async () => {
		root!.render(<AddDesk back={{ label: "Desks", onBack: () => backs++ }} onOpen={(id) => opened.push(id)} finish={finish} />);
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
		expect(text()).not.toContain("Nearby");
		expect(text()).not.toMatch(/look|search|find/i);
		expect(container.querySelector('[role="progressbar"], .spinner, [aria-busy="true"]')).toBeNull();
		// One look, read and never asked again; closing the page ends it.
		expect(sent("desks.discover")[0]).toEqual({});
		expect(sent("desks.discover").filter((params) => Object.keys(params).length === 0)).toHaveLength(1);
		await unmount();
		expect(sent("desks.discover").at(-1)).toEqual({ id: "look", stop: true });
	});

	test("the look ends when the page switches to SSH and the desk stops listening", async () => {
		let listening = true;
		respond = ({ cmd, params }) => {
			if (cmd === "desks.discover") return { id: "look", desks: [], listening: listening && params["stop"] !== true };
			throw new Error(`Unexpected command ${cmd}`);
		};
		await mount();
		await tick();
		await click("Pair over SSH");
		expect(sent("desks.discover").at(-1)).toEqual({ id: "look", stop: true });
		await click("Invitation");
		listening = false;
		await tick();
		const reads = sent("desks.discover").length;
		await tick();
		await tick();
		expect(sent("desks.discover")).toHaveLength(reads);
	});

	test("Finish setup never starts discovery, even with a local desk that supports it", async () => {
		await mount({ deskId: "grizzly-id", name: "Grizzly" });
		await tick();
		expect(sent("desks.discover")).toEqual([]);
		expect(text()).not.toContain("Nearby");
	});

	test("a_discovered_desk_shows_the_code_to_type_there", async () => {
		respond = ({ cmd, params }) => {
			if (cmd === "desks.discover") return { id: "look", desks: [grizzly, studio], listening: params["stop"] !== true };
			if (cmd === "desks.link_found") return { ...claim, name: "Grizzly", code: "482913" };
			if (cmd === "desks.link_settle") return params["yes"] === undefined ? { taken: false } : null;
			throw new Error(`Unexpected command ${cmd}`);
		};
		await mount();
		await tick();
		expect(text()).toContain("Nearby");
		// One line a desk: its name, nothing repeated under it.
		const rows = [...container.querySelectorAll(".set-open")].map((row) => row.textContent);
		expect(rows).toEqual(["Grizzly", "Studio"]);
		expect(text()).not.toContain("On this network");
		// A nearby invitation never offers direct access. The desktop invitation stays first.
		expect(text()).toContain("Settings › Devices › Pair a desktop");
		expect(text().indexOf("Paste an invitation")).toBeLessThan(text().indexOf("Nearby"));
		expect(text()).toContain("Link teammates only");
		expect(text()).toContain("Finish setup");
		expect(text()).toContain("joins the other desk’s Space");
		// A pasted invitation is the only target until cleared. The same look stays active.
		const input = container.querySelector<HTMLInputElement>("#desk-link")!;
		for (const value of ["hotline://pair?p=desktop", ""]) {
			await act(async () => {
				Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value")!.set!.call(input, value);
				input.dispatchEvent(new window.Event("input", { bubbles: true }));
			});
			expect(text().includes("Nearby")).toBe(value === "");
		}
		expect(sent("desks.discover")).toEqual([{}, { id: "look" }]);
		await click("Grizzly");
		expect(sent("desks.link_found")).toEqual([{ desk: grizzly }]);
		expect(text()).toContain("482 913");
		expect(text()).toContain("Type it on Grizzly");
		expect(text()).not.toContain("Nearby");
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
		// Said under the Nearby list, by the desk's name, not under the paste.
		const said = container.querySelector('[aria-label="Nearby"] .refusal');
		expect(said?.textContent).toContain("Couldn't verify Grizzly");
		expect(text()).not.toContain("Try a relay");
		expect(container.querySelector('[aria-label="How to connect"] .refusal')).toBeNull();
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
			if (cmd === "desks.link_found") return { ...claim, name: "Grizzly", code: "482913" };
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
		expect(sent("desks.link_settle").filter((params) => params["yes"] !== undefined)).toEqual([{ ...claim, yes: true }]);
		expect(backs).toBe(1);
		expect(opened).toEqual([]);
		// Answered: leaving says no more.
		await unmount();
		expect(sent("desks.link_settle").filter((params) => params["yes"] === false)).toEqual([]);
	});

	test("a replaced claim is explained while waiting for the other desk", async () => {
		const changed = "That pairing changed. Choose the nearby desk again.";
		respond = ({ cmd }) => {
			if (cmd === "desks.discover") return { id: "look", desks: [grizzly], listening: true };
			if (cmd === "desks.link_found") return { ...claim, name: "Grizzly", code: "482913" };
			throw new Error(changed);
		};
		await mount();
		await tick();
		await click("Grizzly");
		await tick();
		expect(text()).toContain(changed);
		expect(sent("desks.link_settle")).toEqual([claim]);
	});

	test("a stale Done keeps the page open and shows the refusal for the original claim", async () => {
		const changed = "That pairing changed. Choose the nearby desk again.";
		respond = ({ cmd, params }) => {
			if (cmd === "desks.discover") return { id: "look", desks: [grizzly], listening: true };
			if (cmd === "desks.link_found") return { ...claim, name: "Grizzly", code: "482913" };
			if (cmd === "desks.link_settle" && params["yes"] === true) throw new Error(changed);
			return { taken: true };
		};
		await mount();
		await tick();
		await click("Grizzly");
		await tick();
		await click("Done");
		expect(text()).toContain(changed);
		expect(backs).toBe(0);
		await unmount();
		expect(sent("desks.link_settle")).toEqual([claim, { ...claim, yes: true }, { ...claim, yes: false }]);
	});

	test("cancel or leaving the page deletes a found link", async () => {
		respond = ({ cmd, params }) => {
			if (cmd === "desks.discover") return { id: "look", desks: [grizzly], listening: params["stop"] !== true };
			if (cmd === "desks.link_found") return { ...claim, name: "Grizzly", code: "482913" };
			if (cmd === "desks.link_settle") return params["yes"] === undefined ? { taken: true } : null;
			throw new Error(`Unexpected command ${cmd}`);
		};
		await mount();
		await tick();
		await click("Grizzly");
		await click("Cancel");
		expect(sent("desks.link_settle").filter((params) => params["yes"] !== undefined)).toEqual([{ ...claim, yes: false }]);
		expect(backs).toBe(1);
		await unmount();
		root = createRoot(container);
		calls = [];
		await mount();
		await tick();
		await click("Grizzly");
		await unmount();
		expect(sent("desks.link_settle").filter((params) => params["yes"] !== undefined)).toEqual([{ ...claim, yes: false }]);
	});
});
