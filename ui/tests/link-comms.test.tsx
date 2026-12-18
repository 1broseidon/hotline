import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { DeskLink } from "../src/generated/contract";
import { installDom } from "./dom";

/*
 * "Allow cross-desk communications" (George, 2026-12-04): each desk keeps its
 * own side. Where this window holds an owner seat on the other desk too, the
 * one switch on the link's row is both sides, says in a few words when they
 * differ, and one press brings them level. Elsewhere it is this side, and
 * turning it on asks the other desk, whose person answers a card there.
 */

const link = (fields: Partial<Record<keyof DeskLink, unknown>> = {}): DeskLink => ({
	deskId: "grizzly",
	key: "g",
	name: "grizzly",
	dials: true,
	state: "connected",
	teammates: [],
	takesMessages: true,
	thisDeskId: "this-desk", thisDeskKey: "l",
	asking: false,
	asked: false,
	theirSide: "on",
	...(fields as Partial<DeskLink>),
});

test("a link's row says where each side stands in at most five words, and draws the accent only when both are on", async () => {
	const { linkComms } = await import("../src/deskLinks");
	const words = (one: DeskLink, theirs?: boolean) => {
		const comms = linkComms(one, theirs, "This Mac");
		const look = !comms.checked ? "off" : comms.pending ? "pending" : "on";
		return [look, comms.detail ?? "", comms.tone ?? "", comms.asks, comms.both];
	};
	// Both on: the accent.
	expect(words(link())).toEqual(["on", "", "", false, false]);
	// This side off.
	expect(words(link({ takesMessages: false }))).toEqual(["off", "Nothing in or out", "", false, false]);
	// The other side off, as it said: on here, and not live, so the pending look.
	expect(words(link({ theirSide: "off" }))).toEqual(["pending", "Off on grizzly", "", false, false]);
	// Waiting on the other desk: this desk's ask unsent or unanswered, or its card up there.
	expect(words(link({ asking: true, theirSide: undefined }))).toEqual(["pending", "Waiting on grizzly", "", false, false]);
	expect(words(link({ theirSide: "asked" }))).toEqual(["pending", "Waiting on grizzly", "", false, false]);
	// Declined there: this side was turned back off by it, said in the danger tone.
	expect(words(link({ takesMessages: false, theirSide: "declined" }))).toEqual(["off", "grizzly declined", "danger", false, false]);
	// Turned on again by the person while the no stands there: on, not live, the no said.
	expect(words(link({ theirSide: "declined" }))).toEqual(["pending", "grizzly declined", "danger", false, false]);
	// Its ask waiting out the day there still says the no, not that it waits.
	expect(words(link({ theirSide: "declined", asking: true }))).toEqual(["pending", "grizzly declined", "danger", false, false]);
	// The other desk asks this one: amber, and the row answers it in place of the switch.
	expect(words(link({ takesMessages: false, asked: true, theirSide: "on" }))).toEqual(["off", "grizzly is asking", "warn", true, false]);
	// An older desk says no side: nothing is claimed for it.
	expect(words(link({ theirSide: undefined }))).toEqual(["on", "", "", false, false]);
	// As owner of both: one switch, on only when both are; differing sides say which, and that a press sets both.
	expect(words(link(), true)).toEqual(["on", "", "", false, true]);
	expect(words(link(), false)).toEqual(["off", "grizzly off · sets both", "", false, true]);
	expect(words(link({ takesMessages: false }), true)).toEqual(["off", "This Mac off · sets both", "", false, true]);
	expect(words(link({ takesMessages: false }), false)).toEqual(["off", "Off on both desks", "", false, true]);
	for (const [one, theirs] of [
		[link({ name: "s223265", takesMessages: false, asked: true }), undefined],
		[link({ name: "s223265" }), false],
		[link({ name: "s223265", takesMessages: false }), true],
	] as const) {
		const detail = linkComms(one, theirs, "This Mac").detail ?? "";
		expect(detail.split(" ").filter((word) => word !== "·").length).toBeLessThanOrEqual(5);
	}
});

let teardown: () => Promise<void>;
let restores: (() => void)[];
let asked: { desk: string; cmd: string; params: unknown }[];

beforeEach(async () => {
	({ teardown } = installDom());
	restores = [];
	asked = [];
});

afterEach(async () => {
	const { replaceDesks } = await import("../src/desks");
	for (const restore of restores.reverse()) restore();
	replaceDesks([]);
	await teardown();
});

/**
 * What a seat on grizzly says it can do in its hello (`Seat::capabilities`): an owner paired before 0.53
 * keeps the link commands and is offered no invitation; an owner phone has neither; a companion nothing.
 */
const OWNER_SEAT = ["agentSwitch", "deskLinks"];
const PHONE_OWNER_SEAT = ["agentSwitch"];

/** The window on this computer's desk and grizzly, a server it holds a seat on; `owner` says whether that seat is an owner's, or what its hello granted. */
async function window(here: DeskLink, grizzlySide: boolean, owner: boolean | readonly string[]) {
	const granted = owner === true ? OWNER_SEAT : owner === false ? [] : owner;
	const { wireFor, replaceDesks, setActiveDesk, LOCAL_DESK } = await import("../src/desks");
	const desk = (id: string, kind: "local" | "remote") => ({ id, name: id === LOCAL_DESK ? "This computer" : "grizzly", kind, origin: "http://127.0.0.1:1", token: `t-${id}`, ...(kind === "remote" ? { key: "g", state: "open" as const } : {}) });
	replaceDesks([desk(LOCAL_DESK, "local"), desk("grizzly", "remote")]);
	setActiveDesk(LOCAL_DESK);
	let mine = here;
	let theirs = grizzlySide;
	const own = wireFor(LOCAL_DESK);
	const local = spyOn(own, "command").mockImplementation((async (cmd: string, params: { on?: boolean }) => {
		asked.push({ desk: "local", cmd, params });
		if (cmd === "desks.take_messages") mine = { ...mine, takesMessages: params.on === true };
		if (cmd === "desks.links") return [mine];
		return null;
	}) as typeof own.command);
	const server = wireFor("grizzly");
	const remote = spyOn(server, "command").mockImplementation((async (cmd: string, params: { on?: boolean }) => {
		asked.push({ desk: "grizzly", cmd, params });
		if (cmd === "desks.take_messages") theirs = params.on === true;
		if (cmd === "desks.links") return [link({ deskId: "this-desk", key: "l", thisDeskKey: "g", name: "laptop", thisDeskId: "grizzly", takesMessages: theirs })];
		return null;
	}) as typeof server.command);
	const can = spyOn(server, "can").mockImplementation((name: string) => granted.includes(name));
	restores.push(() => local.mockRestore(), () => remote.mockRestore(), () => can.mockRestore());
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { DesksSection } = await import("../src/components/DesksSection");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<DesksSection onAddDesk={() => {}} />));
	await act(async () => new Promise((done) => setTimeout(done, 20)));
	return { container, root, act };
}

const settle = async (act: (fn: () => Promise<void>) => Promise<void>) => act(async () => new Promise((done) => setTimeout(done, 20)));

test("as owner of both desks, the one switch is both sides: differing, it says so and one press brings them level, asking nobody", async () => {
	const { container, root, act } = await window(link(), false, true);
	const box = () => container.querySelector<HTMLInputElement>('input[aria-label="Allow cross-desk communications with grizzly, both desks"]');
	expect(box()).not.toBeNull();
	expect(box()?.checked).toBe(false);
	expect(container.textContent).toContain("grizzly off · sets both");
	asked = [];
	await act(async () => box()!.click());
	await settle(act);
	const sets = asked.filter((one) => one.cmd === "desks.take_messages");
	// Theirs first, over the owner seat there, then this side; neither asks the other.
	expect(sets).toEqual([
		{ desk: "grizzly", cmd: "desks.take_messages", params: { deskId: "this-desk", key: "l", on: true, quiet: true } },
		{ desk: "local", cmd: "desks.take_messages", params: { deskId: "grizzly", key: "g", on: true, quiet: true } },
	]);
	expect(box()?.checked).toBe(true);
	expect(container.textContent).not.toContain("sets both");
	await act(async () => root.unmount());
});

test("with only a companion's seat on the other desk, the switch is this side, and on asks the other desk", async () => {
	const { container, root, act } = await window(link({ takesMessages: false }), false, false);
	const box = () => container.querySelector<HTMLInputElement>('input[aria-label="Allow cross-desk communications with grizzly"]');
	expect(box()).not.toBeNull();
	expect(container.textContent).toContain("Nothing in or out");
	await act(async () => box()!.click());
	await settle(act);
	const sets = asked.filter((one) => one.cmd === "desks.take_messages");
	expect(sets).toEqual([{ desk: "local", cmd: "desks.take_messages", params: { deskId: "grizzly", key: "g", on: true } }]);
	expect(asked.some((one) => one.desk === "grizzly" && one.cmd === "desks.take_messages")).toBe(false);
	await act(async () => root.unmount());
});

/* A seat whose hello grants `agentSwitch` without the link commands (an owner phone's grant) would be
 * refused `desks.take_messages` there: the switch is this side alone, as a companion's (task-606). */
test("with an owner seat that lacks the link commands, the switch asks the other desk for no link commands", async () => {
	const { container, root, act } = await window(link({ takesMessages: false }), false, PHONE_OWNER_SEAT);
	const box = () => container.querySelector<HTMLInputElement>('input[aria-label="Allow cross-desk communications with grizzly"]');
	expect(box()).not.toBeNull();
	await act(async () => box()!.click());
	await settle(act);
	expect(asked.filter((one) => one.desk === "grizzly" && one.cmd !== "spaces.status")).toEqual([]);
	await act(async () => root.unmount());
});

test("the other desk's ask shows on its row in amber words, answered there by Allow or Deny in place of the switch", async () => {
	const { container, root, act } = await window(link({ takesMessages: false, asked: true }), false, false);
	expect(container.querySelector('.set-row-detail[data-tone="warn"]')?.textContent).toBe("grizzly is asking");
	expect(container.querySelector('input[aria-label="Allow cross-desk communications with grizzly"]')).toBeNull();
	const key = (words: string) => [...container.querySelectorAll("button")].find((one) => one.textContent === words);
	expect(key("Allow")).toBeDefined();
	expect(key("Deny")).toBeDefined();
	await act(async () => key("Deny")!.click());
	await settle(act);
	expect(asked.filter((one) => one.cmd === "desks.answer_comms")).toEqual([{ desk: "local", cmd: "desks.answer_comms", params: { deskId: "grizzly", key: "g", allow: false } }]);
	await act(async () => root.unmount());
});

test("on here with the other side off is drawn on, in the pending look, and says it is not live", async () => {
	const { container, root, act } = await window(link({ theirSide: "off" }), false, false);
	const box = container.querySelector<HTMLInputElement>('input[aria-label="Allow cross-desk communications with grizzly"]');
	expect(box?.checked).toBe(true);
	expect(box?.getAttribute("aria-checked")).toBe("true");
	expect(box?.dataset["pending"]).toBe("true");
	expect(box?.getAttribute("aria-description")).toBe("Not live yet");
	await act(async () => root.unmount());
});

test("declined, the row says so in the danger tone with the switch off", async () => {
	const { container, root, act } = await window(link({ takesMessages: false, theirSide: "declined" }), false, false);
	expect(container.querySelector('.set-row-detail[data-tone="danger"]')?.textContent).toBe("grizzly declined");
	const box = container.querySelector<HTMLInputElement>('input[aria-label="Allow cross-desk communications with grizzly"]');
	expect(box?.checked).toBe(false);
	expect(box?.dataset["pending"]).toBeUndefined();
	await act(async () => root.unmount());
});

test("a linked desk's ask is read from the desk's room as it moves, by the name the desk gives it", async () => {
	const { linkAsksOf } = await import("../src/room");
	const room = new Map<string, Record<string, unknown>>([
		["desk_link:grizzly", { kind: "desk_link", id: "desk_link:grizzly", key: "pin-grizzly", deskId: "grizzly", name: "grizzly.example.net", askedAt: 20 }],
		["desk_link:attic", { kind: "desk_link", id: "desk_link:attic", key: "pin-attic", deskId: "attic", name: "attic.local", called: "Attic", askedAt: 10 }],
		["desk_link:quiet", { kind: "desk_link", id: "desk_link:quiet", key: "pin-quiet", deskId: "quiet", name: "quiet" }],
		["desk_link:gone", { kind: "desk_link", id: "desk_link:gone", key: "pin-gone", deskId: "gone", deleted: true, askedAt: 5 }],
	]);
	const asks = linkAsksOf("local", room);
	expect(asks.map((one) => [one.from, one.name, one.ts])).toEqual([
		["attic", "Attic", 10],
		["grizzly", "grizzly", 20],
	]);
	expect(asks.map((ask) => ask.fromKey)).toEqual(["pin-attic", "pin-grizzly"]);
	expect(new Set(asks.map((one) => one.key)).size).toBe(2);
});

test("the card names the asking desk and nothing it wrote, and Allow or Deny answers it on the desk whose card it is", async () => {
	const { wireFor, replaceDesks, LOCAL_DESK } = await import("../src/desks");
	replaceDesks([{ id: LOCAL_DESK, name: "This computer", kind: "local", origin: "http://127.0.0.1:1", token: "t" }]);
	const own = wireFor(LOCAL_DESK);
	const command = spyOn(own, "command").mockImplementation((async (cmd: string, params: unknown) => {
		asked.push({ desk: "local", cmd, params });
		if (cmd === "desks.links") return [];
		return null;
	}) as typeof own.command);
	restores.push(() => command.mockRestore());
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { LinkAskCard } = await import("../src/components/LinkAskCard");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	for (const [key, allow] of [
		["Allow", true],
		["Deny", false],
	] as const) {
		const ask = { deskId: LOCAL_DESK, from: "grizzly", fromKey: "g", name: "grizzly", ts: allow ? 1 : 2, key: `local\u0000link-ask:grizzly:${allow ? 1 : 2}` };
		await act(async () => root.render(<LinkAskCard key={ask.key} ask={ask} />));
		expect(container.textContent).toContain("grizzly wants cross-desk communications");
		expect(container.querySelector(".ask-why")?.textContent).toBe("Teammates can message across desks");
		const button = [...container.querySelectorAll("button")].find((one) => one.textContent === key);
		await act(async () => button!.click());
		await settle(act);
		expect(asked.filter((one) => one.cmd === "desks.answer_comms").at(-1)).toEqual({ desk: "local", cmd: "desks.answer_comms", params: { deskId: "grizzly", key: "g", allow } });
	}
	await act(async () => root.unmount());
});

test("a desk's ask reaches the window by its room's push and goes when it is answered, with no asking", async () => {
	const { Wire } = await import("../src/wire");
	const { wireFor, replaceDesks, LOCAL_DESK } = await import("../src/desks");
	replaceDesks([{ id: LOCAL_DESK, name: "This computer", kind: "local", origin: "http://127.0.0.1:1", token: "t" }]);
	type Handlers = { snapshot(items: unknown[]): void; event(item: unknown): void };
	let room: Handlers | null = null;
	const subscribe = spyOn(Wire.prototype, "subscribe").mockImplementation(((target: unknown, handlers: Handlers) => {
		if (target === "room") {
			room = handlers;
			handlers.snapshot([{ kind: "desk_link", id: "desk_link:grizzly", key: "pin-grizzly", deskId: "grizzly", name: "grizzly", paused: true, askedAt: 7 }]);
		} else handlers.snapshot([]);
		return () => {};
	}) as unknown as InstanceType<typeof Wire>["subscribe"]);
	const own = wireFor(LOCAL_DESK);
	const command = spyOn(own, "command").mockImplementation((async (cmd: string) => {
		asked.push({ desk: "local", cmd, params: null });
		return null;
	}) as typeof own.command);
	restores.push(() => subscribe.mockRestore(), () => command.mockRestore());
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { useLinkAsks } = await import("../src/room");
	let seen: string[] = [];
	function Probe() {
		seen = useLinkAsks([LOCAL_DESK]).map((ask) => `${ask.name}@${ask.ts}`);
		return null;
	}
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<Probe />));
	expect(seen).toEqual(["grizzly@7"]);
	await act(async () => room!.event({ kind: "desk_link", id: "desk_link:grizzly", key: "pin-grizzly", deskId: "grizzly", name: "grizzly", paused: true, declinedAt: 9 }));
	expect(seen).toEqual([]);
	expect(asked).toEqual([]);
	await act(async () => root.unmount());
});

test("off as owner of both turns this side off first, and the other desk out of reach leaves it off", async () => {
	const { wireFor, replaceDesks, setActiveDesk, LOCAL_DESK } = await import("../src/desks");
	replaceDesks([
		{ id: LOCAL_DESK, name: "This computer", kind: "local", origin: "http://127.0.0.1:1", token: "t" },
		{ id: "grizzly", name: "grizzly", key: "g", kind: "remote", origin: "http://127.0.0.1:1", token: "t2", state: "open" },
	]);
	setActiveDesk(LOCAL_DESK);
	const sent: string[] = [];
	const own = wireFor(LOCAL_DESK);
	const local = spyOn(own, "command").mockImplementation((async (cmd: string, params: { on?: boolean }) => {
		sent.push(`local ${cmd}${cmd === "desks.take_messages" ? ` ${params.on}` : ""}`);
		return cmd === "desks.links" ? [link()] : null;
	}) as typeof own.command);
	const server = wireFor("grizzly");
	const remote = spyOn(server, "command").mockImplementation((async (cmd: string) => {
		sent.push(`grizzly ${cmd}`);
		if (cmd === "desks.links") return [link({ deskId: "this-desk", key: "l", thisDeskId: "grizzly", thisDeskKey: "g" })];
		throw new Error("The desk disconnected.");
	}) as typeof server.command);
	const can = spyOn(server, "can").mockImplementation((name) => name === "deskLinks");
	restores.push(() => local.mockRestore(), () => remote.mockRestore(), () => can.mockRestore());
	const { setBothSides } = await import("../src/deskLinks");
	let thrown = "";
	try {
		await setBothSides(link(), false);
	} catch (error) {
		thrown = String(error);
	}
	expect(thrown).toContain("The desk disconnected.");
	expect(sent.indexOf("local desks.take_messages false")).toBeGreaterThanOrEqual(0);
	expect(sent.indexOf("local desks.take_messages false")).toBeLessThan(sent.indexOf("grizzly desks.take_messages"));
	// On keeps the other order: the other desk first, this side still off if it fails.
	sent.length = 0;
	await setBothSides(link({ takesMessages: false }), true).catch(() => {});
	expect(sent.filter((one) => one.includes("take_messages"))).toEqual(["grizzly desks.take_messages"]);
});

test("two links sharing a first label are named on the card as on their rows: each by its whole name", async () => {
	const { linkAsksOf } = await import("../src/room");
	const room = new Map<string, Record<string, unknown>>([
		["desk_link:a", { kind: "desk_link", id: "desk_link:a", key: "pin-a", deskId: "a", name: "hotline.a.example", askedAt: 1 }],
		["desk_link:b", { kind: "desk_link", id: "desk_link:b", key: "pin-b", deskId: "b", name: "HOTLINE.b.example", askedAt: 2 }],
		["desk_link:c", { kind: "desk_link", id: "desk_link:c", key: "pin-c", deskId: "c", name: "grizzly.example.net", askedAt: 3 }],
		["desk_link:d", { kind: "desk_link", id: "desk_link:d", key: "pin-d", deskId: "d", name: "attic.example.net", called: "Grizzly" }],
		["desk_link:e", { kind: "desk_link", id: "desk_link:e", key: "pin-e", deskId: "e", name: "10.0.0.12", askedAt: 4 }],
	]);
	expect(linkAsksOf("local", room).map((ask) => ask.name)).toEqual(["hotline.a.example", "HOTLINE.b.example", "grizzly.example.net", "10.0.0.12"]);
});

test("the paired occupant of another link's id gets no reads or changes", async () => {
	const collision = link({ key: "other", name: "Cabin" });
	const { root, act } = await window(collision, true, true);
	const { setBothSides } = await import("../src/deskLinks");
	await expect(setBothSides(collision, true)).rejects.toThrow();
	expect(asked.filter((one) => one.desk === "grizzly")).toEqual([]);
	await act(async () => root.unmount());
});

test("a reverse link pinning a different local key cannot grant a two-sided switch", async () => {
	const collision = link({ thisDeskKey: "changed" });
	const { root, act, container } = await window(collision, true, true);
	expect(container.querySelector('input[aria-label*="both desks"]')).toBeNull();
	const { setBothSides } = await import("../src/deskLinks");
	await expect(setBothSides(collision, true)).rejects.toThrow();
	expect(asked.filter((one) => one.cmd === "desks.take_messages")).toEqual([]);
	await act(async () => root.unmount());
});

test("an older link without a pin keeps its own controls and never reads the paired desk", async () => {
	const { root, act, container } = await window(link({ key: undefined, name: "Cabin" }), true, true);
	expect(container.querySelector('button[aria-label="More for Cabin"]') !== null).toBe(true);
	expect(container.querySelector('button[aria-label="More for grizzly"]') !== null).toBe(true);
	expect(asked.filter((one) => one.desk === "grizzly")).toEqual([]);
	await act(async () => root.unmount());
});
