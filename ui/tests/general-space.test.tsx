import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Window } from "happy-dom";
import type { Root } from "react-dom/client";
import type { SpaceMembersAnswer } from "../src/generated/contract";
import type { Handlers } from "../src/wire";
import { installDom } from "./dom";

/*
 * General is the Space's: where this computer's desk keeps the Space's
 * settings it reads and writes through that desk whichever desk the box
 * has chosen, and says once that what it sets is kept in the Space. A desk
 * without them keeps them as its own. What stays each desk's own, new
 * teammates and link previews, is on that desk's Providers and Tools.
 */

const observer = { ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } };
const boot = installDom(observer);
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { Settings } = await import("../src/components/Settings");
const { LOCAL_DESK, replaceDesks, setActiveDesk } = await import("../src/desks");
const { refreshSpaces } = await import("../src/spaces");
const { Refused, Wire } = await import("../src/wire");
await boot.teardown();

const LOCAL = { id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "ws://gs-local", token: "t" };
const PI = { id: "gs-pi4", key: "gs-pin", name: "pi4", kind: "remote" as const, origin: "ws://gs-pi4", token: "t", state: "open" as const };
const SPACE = { id: "b7c1e2d4-5f6a-4b8c-9d0e-1f2a3b4c5d6e", name: "Dev Space" };

let dom: Window;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
/** Each desk's room, by its origin. */
let rooms: Record<string, Record<string, unknown>>;
/** The desks whose hello says they keep the Space's settings. */
let keeping: Set<string>;
/** What a desk says when it refuses `settings.update`, if it does. */
let refusal: Error | null;
/** The desks that say no Space. */
let spaceless: Set<string>;
/** What this computer's desk answers for the Space's list. */
let members: SpaceMembersAnswer | null;
let sent: { origin: string; cmd: string; params: Record<string, unknown> }[];

type Self = { endpoint: { origin: string } };

beforeEach(async () => {
	({ dom, teardown } = installDom(observer));
	(dom as unknown as { __hotlineDesk: unknown }).__hotlineDesk = { platform: "macos", origin: LOCAL.origin, token: "t", version: "0.53.0", dataDir: "/tmp" };
	rooms = {
		[LOCAL.origin]: { personName: "Ada", inboxKeepDays: 30 },
		[PI.origin]: { personName: "Pi", inboxKeepDays: 7 },
	};
	keeping = new Set([LOCAL.origin, PI.origin]);
	refusal = null;
	spaceless = new Set();
	members = null;
	sent = [];
	spyOn(Wire.prototype, "subscribe").mockImplementation(function (this: Self, target: unknown, handlers: Handlers<unknown, unknown>) {
		if (target === "room") handlers.snapshot(Object.entries(rooms[this.endpoint.origin] ?? {}).map(([id, value]) => ({ kind: "setting", id, value })));
		else handlers.snapshot([]);
		return () => {};
	} as unknown as InstanceType<typeof Wire>["subscribe"]);
	spyOn(Wire.prototype, "can").mockImplementation(function (this: Self, name: string) {
		return name === "spaceSettings" && keeping.has(this.endpoint.origin);
	});
	spyOn(Wire.prototype, "command").mockImplementation(async function (this: Self, cmd: string, params: Record<string, unknown>) {
		sent.push({ origin: this.endpoint.origin, cmd, params });
		if (cmd === "spaces.status") return spaceless.has(this.endpoint.origin) ? null : { ...SPACE };
		if (cmd === "spaces.members") return this.endpoint.origin === LOCAL.origin ? members : null;
		if (cmd === "capabilities.options") return null;
		if (cmd === "websearch.status") return { providers: [] };
		if (cmd === "harness.updates") return { harnesses: [], checkedAt: 1 };
		if (cmd === "backends.list") return [
			{ id: "hotline", name: "Hotline Agent", kind: "hotline", available: true },
			{ id: "claude", name: "Claude Code", kind: "acp", available: true },
		];
		if (cmd === "settings.update" && refusal !== null) throw refusal;
		return [];
	} as unknown as InstanceType<typeof Wire>["command"]);
	replaceDesks([LOCAL, PI]);
	await act(async () => setActiveDesk(PI.id));
	await act(async () => refreshSpaces());
	await settle();
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});
afterEach(async () => {
	await act(async () => root.unmount());
	replaceDesks([]);
	await teardown();
});

async function settle() {
	await act(async () => {
		await new Promise((resolve) => setTimeout(resolve, 0));
	});
}
async function draw(node: React.ReactNode) {
	await act(async () => root.render(node));
	await settle();
}
async function press(element: Element | null | undefined) {
	if (!element) throw new Error(`Nothing to press: ${container.textContent}`);
	await act(async () => (element as HTMLElement).click());
	await settle();
}
async function type(input: HTMLInputElement, text: string) {
	await act(async () => {
		input.focus();
		Object.getOwnPropertyDescriptor(dom.HTMLInputElement.prototype, "value")!.set!.call(input, text);
		input.dispatchEvent(new window.Event("input", { bubbles: true }));
	});
	await act(async () => input.blur());
	await settle();
}
const nameField = () => container.querySelector<HTMLInputElement>("#setting-person-name")!;
const kept = () => container.querySelector(".set-scope")?.getAttribute("title");
const updates = () => sent.filter((one) => one.cmd === "settings.update").map(({ origin, params }) => [origin, params["patch"]]);
const refusals = () => [...container.querySelectorAll(".refusal-message")].map((one) => one.textContent);

describe("General", () => {
	test("with this computer's desk keeping the Space's settings it goes through that desk, whichever is chosen, and says it is kept in the Space", async () => {
		for (const desk of [PI, LOCAL]) {
			await act(async () => setActiveDesk(desk.id));
			await draw(<Settings key={desk.id} section="general" />);
			expect(nameField().value, desk.id).toBe("Ada");
			expect(kept(), desk.id).toBe("Kept in Dev Space");
			expect(container.querySelectorAll(".set-scope"), desk.id).toHaveLength(1);
			expect(container.querySelector(".set-scope")?.textContent, desk.id).toBe("Kept in Dev Space");
		}
		await act(async () => setActiveDesk(PI.id));
		await draw(<Settings key="again" section="general" />);
		await type(nameField(), "Grace");
		expect(updates()).toEqual([[LOCAL.origin, { personName: "Grace" }]]);
	});

	test("a computer still on its way into the Space keeps its own, though it is shown with the Space", async () => {
		spaceless.add(PI.origin);
		keeping = new Set([LOCAL.origin]);
		members = {
			space: SPACE, devices: [], log: [], records: [], comms: true,
			desks: [{ deskId: "studio", key: "studio-key", name: "Studio", state: "inSpace", self: true, kind: "desktop" }],
			joining: [{ deskId: PI.id, key: PI.key }],
		};
		await act(async () => refreshSpaces());
		await settle();
		await draw(<Settings section="general" />);
		expect(nameField().value).toBe("Pi");
		expect(kept()).toBe("Kept on pi4");
		await type(nameField(), "Grace");
		expect(updates()).toEqual([[PI.origin, { personName: "Grace" }]]);
	});

	test("where no desk keeps the Space's settings it is the chosen desk's, named as the desk", async () => {
		keeping.clear();
		await draw(<Settings section="general" />);
		expect(nameField().value).toBe("Pi");
		expect(kept()).toBe("Kept on pi4");
		await type(container.querySelector<HTMLInputElement>("#setting-keep-days")!, "14");
		expect(updates()).toEqual([[PI.origin, { inboxKeepDays: 14 }]]);
	});

	test("where only the chosen desk keeps them it goes through that desk, and still says the Space", async () => {
		keeping = new Set([PI.origin]);
		await draw(<Settings section="general" />);
		expect(nameField().value).toBe("Pi");
		expect(kept()).toBe("Kept in Dev Space");
		await type(nameField(), "Grace");
		expect(updates()).toEqual([[PI.origin, { personName: "Grace" }]]);
	});

	test("a change the desk may not make for the Space is said in its words; any other in ours", async () => {
		refusal = new Refused("Change this on a desktop.", "rule");
		await draw(<Settings section="general" />);
		await type(container.querySelector<HTMLInputElement>("#setting-keep-days")!, "14");
		expect(refusals()).toEqual(["Change this on a desktop."]);
		expect(container.querySelector<HTMLInputElement>("#setting-keep-days")!.value).toBe("30");
		refusal = new Error("Hotline is not connected.");
		await type(nameField(), "Grace");
		expect(refusals()).toEqual(["Couldn't save your name"]);
	});

	test("through a server, a rule only a desktop changes is refused in the desk's words and each row keeps what is stored", async () => {
		keeping = new Set([PI.origin]);
		rooms[PI.origin] = { ...rooms[PI.origin], quietTurnsPerHour: 20, archiveAfterDays: 30 };
		refusal = new Refused("Change this on a desktop.", "rule");
		await draw(<Settings section="general" />);
		expect(kept()).toBe("Kept in Dev Space");
		const number = (id: string) => container.querySelector<HTMLInputElement>(id)!;
		await type(number("#setting-keep-days"), "14");
		await type(number("#setting-quiet-turns"), "40");
		await press(container.querySelector('[aria-label^="Archive a teammate after"]'));
		await press([...document.querySelectorAll('[role="menuitem"]')].find((one) => one.textContent?.startsWith("Never")));
		expect(updates()).toEqual([
			[PI.origin, { inboxKeepDays: 14 }],
			[PI.origin, { quietTurnsPerHour: 40 }],
			[PI.origin, { archiveAfterDays: null }],
		]);
		expect([number("#setting-keep-days").value, number("#setting-quiet-turns").value]).toEqual(["7", "20"]);
		expect(container.querySelector('[aria-label^="Archive a teammate after"]')?.textContent).toContain("1 month");
		expect(refusals()).toEqual(["Change this on a desktop."]);
	});

	test("it holds only you and the conversations: new teammates and link previews are the desk's", async () => {
		await draw(<Settings section="general" />);
		const titles = [...container.querySelectorAll("section.set-group .set-group-title")].map((one) => one.textContent);
		expect(titles).toEqual(["You", "Conversations"]);
		expect(container.textContent).not.toMatch(/Agent|Model|Link previews/);
	});
});

describe("what stays each desk's own", () => {
	test("New teammates is on the chosen desk's Agents, and its agent is set there", async () => {
		for (const desk of [PI, LOCAL]) {
			sent = [];
			await act(async () => setActiveDesk(desk.id));
			await draw(<Settings key={desk.id} section="agents" />);
			const titles = [...container.querySelectorAll("section.set-group .set-group-title")].map((one) => one.textContent);
			expect(titles, desk.id).toContain("New teammates");
			await press([...container.querySelectorAll(".set-open")].find((one) => one.getAttribute("aria-label")?.startsWith("Agent:")));
			expect(container.querySelector("h2.set-title")?.textContent, desk.id).toBe("Agent");
			expect(container.querySelector(".set-back")?.textContent, desk.id).toBe("Agents");
			await press([...container.querySelectorAll("button")].find((one) => one.textContent?.startsWith("More agents")));
			await press(container.querySelector('input[data-backend-id="claude"]'));
			expect(updates(), desk.id).toEqual([[desk.origin, { defaultBackendId: "claude" }]]);
		}
	});

	test("Link previews is on the chosen desk's Tools", async () => {
		for (const desk of [PI, LOCAL]) {
			sent = [];
			await act(async () => setActiveDesk(desk.id));
			await draw(<Settings key={desk.id} section="tools" />);
			const toggle = container.querySelector<HTMLInputElement>('input[role="switch"][aria-label="Link previews"]')!;
			expect(toggle.closest("section.set-group")?.querySelector(".set-group-title")?.textContent, desk.id).toBe("Links");
			await press(toggle);
			expect(updates(), desk.id).toEqual([[desk.origin, { linkPreviews: false }]]);
		}
	});
});
