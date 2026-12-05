import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { DeskLink } from "../src/generated/contract";
import { installDom } from "./dom";

/*
 * "Allow cross desk communications" (George, 2026-12-04): each desk keeps its
 * own side. Where this window holds an owner seat on the other desk too, the
 * one switch on the link's row is both sides, says in a few words when they
 * differ, and one press brings them level. Elsewhere it is this side, and
 * turning it on asks the other desk, whose person answers a card there.
 */

const link = (fields: Partial<Record<keyof DeskLink, unknown>> = {}): DeskLink => ({
	deskId: "grizzly",
	name: "grizzly",
	dials: true,
	state: "connected",
	teammates: [],
	takesMessages: true,
	thisDeskId: "this-desk",
	asking: false,
	asked: false,
	theirSide: "on",
	...(fields as Partial<DeskLink>),
});

test("a link's row says where each side stands in at most five words", async () => {
	const { linkComms } = await import("../src/deskLinks");
	const words = (one: DeskLink, theirs?: boolean) => {
		const comms = linkComms(one, theirs, "this Mac");
		return [comms.checked, comms.detail ?? "", comms.needsYou, comms.both];
	};
	// Both on.
	expect(words(link())).toEqual([true, "", false, false]);
	// This side off.
	expect(words(link({ takesMessages: false }))).toEqual([false, "Nothing in or out", false, false]);
	// The other side off, as it said.
	expect(words(link({ theirSide: "off" }))).toEqual([true, "Off on grizzly", false, false]);
	// Waiting on the other desk: this desk's ask unsent or unanswered, or its card up there.
	expect(words(link({ asking: true, theirSide: undefined }))).toEqual([true, "Waiting on grizzly", false, false]);
	expect(words(link({ theirSide: "asked" }))).toEqual([true, "Waiting on grizzly", false, false]);
	// Declined there.
	expect(words(link({ theirSide: "declined" }))).toEqual([true, "grizzly declined", false, false]);
	// The other desk asks this one: the person is needed, amber.
	expect(words(link({ takesMessages: false, asked: true, theirSide: "on" }))).toEqual([false, "grizzly is asking", true, false]);
	// An older desk says no side: nothing is claimed for it.
	expect(words(link({ theirSide: undefined }))).toEqual([true, "", false, false]);
	// As owner of both: one switch, on only when both are; differing sides say which.
	expect(words(link(), true)).toEqual([true, "", false, true]);
	expect(words(link(), false)).toEqual([false, "Off on grizzly", false, true]);
	expect(words(link({ takesMessages: false }), true)).toEqual([false, "Off on this Mac", false, true]);
	expect(words(link({ takesMessages: false }), false)).toEqual([false, "Off on both desks", false, true]);
	for (const one of [link({ name: "s223265.wholesaleinternet.net", takesMessages: false, asked: true })]) {
		const detail = linkComms(one, undefined, "this Mac").detail ?? "";
		expect(detail.split(" ").length).toBeLessThanOrEqual(5);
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

/** The window on this computer's desk and grizzly, a server it holds a seat on; `owner` says whether that seat is an owner's. */
async function window(here: DeskLink, grizzlySide: boolean, owner: boolean) {
	const { wireFor, replaceDesks, setActiveDesk, LOCAL_DESK } = await import("../src/desks");
	const desk = (id: string, kind: "local" | "remote") => ({ id, name: id === LOCAL_DESK ? "This computer" : "grizzly", kind, origin: "http://127.0.0.1:1", token: `t-${id}`, ...(kind === "remote" ? { state: "open" as const } : {}) });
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
		if (cmd === "desks.links") return [link({ deskId: "this-desk", name: "laptop", thisDeskId: "grizzly", takesMessages: theirs })];
		return null;
	}) as typeof server.command);
	const can = spyOn(server, "can").mockImplementation((name: string) => owner && name === "agentSwitch");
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
	const box = () => container.querySelector<HTMLInputElement>('input[aria-label="Allow cross desk communications with grizzly, both desks"]');
	expect(box()).not.toBeNull();
	expect(box()?.checked).toBe(false);
	expect(container.textContent).toContain("Off on grizzly");
	asked = [];
	await act(async () => box()!.click());
	await settle(act);
	const sets = asked.filter((one) => one.cmd === "desks.take_messages");
	// Theirs first, over the owner seat there, then this side; neither asks the other.
	expect(sets).toEqual([
		{ desk: "grizzly", cmd: "desks.take_messages", params: { deskId: "this-desk", on: true, quiet: true } },
		{ desk: "local", cmd: "desks.take_messages", params: { deskId: "grizzly", on: true, quiet: true } },
	]);
	expect(box()?.checked).toBe(true);
	expect(container.textContent).not.toContain("Off on");
	await act(async () => root.unmount());
});

test("with only a companion's seat on the other desk, the switch is this side, and on asks the other desk", async () => {
	const { container, root, act } = await window(link({ takesMessages: false }), false, false);
	const box = () => container.querySelector<HTMLInputElement>('input[aria-label="Allow cross desk communications with grizzly"]');
	expect(box()).not.toBeNull();
	expect(container.textContent).toContain("Nothing in or out");
	await act(async () => box()!.click());
	await settle(act);
	const sets = asked.filter((one) => one.cmd === "desks.take_messages");
	expect(sets).toEqual([{ desk: "local", cmd: "desks.take_messages", params: { deskId: "grizzly", on: true } }]);
	expect(asked.some((one) => one.desk === "grizzly" && one.cmd === "desks.take_messages")).toBe(false);
	await act(async () => root.unmount());
});

test("the other desk's ask shows on its row in amber words, and the switch there is the yes", async () => {
	const { container, root, act } = await window(link({ takesMessages: false, asked: true }), false, false);
	expect(container.textContent).toContain("grizzly is asking");
	expect(container.querySelector('.set-row-detail[data-tone="warn"]')?.textContent).toBe("grizzly is asking");
	await act(async () => root.unmount());
});

test("a linked desk's ask is read from the desk's room as it moves, by the name the desk gives it", async () => {
	const { linkAsksOf } = await import("../src/room");
	const room = new Map<string, Record<string, unknown>>([
		["desk_link:grizzly", { kind: "desk_link", id: "desk_link:grizzly", deskId: "grizzly", name: "grizzly.example.net", askedAt: 20 }],
		["desk_link:attic", { kind: "desk_link", id: "desk_link:attic", deskId: "attic", name: "attic.local", called: "Attic", askedAt: 10 }],
		["desk_link:quiet", { kind: "desk_link", id: "desk_link:quiet", deskId: "quiet", name: "quiet" }],
		["desk_link:gone", { kind: "desk_link", id: "desk_link:gone", deskId: "gone", deleted: true, askedAt: 5 }],
	]);
	const asks = linkAsksOf("local", room);
	expect(asks.map((one) => [one.from, one.name, one.ts])).toEqual([
		["attic", "Attic", 10],
		["grizzly", "grizzly", 20],
	]);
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
		const ask = { deskId: LOCAL_DESK, from: "grizzly", name: "grizzly", ts: allow ? 1 : 2, key: `local\u0000link-ask:grizzly:${allow ? 1 : 2}` };
		await act(async () => root.render(<LinkAskCard key={ask.key} ask={ask} />));
		expect(container.textContent).toContain("grizzly wants cross desk communications");
		const button = [...container.querySelectorAll("button")].find((one) => one.textContent === key);
		await act(async () => button!.click());
		await settle(act);
		expect(asked.filter((one) => one.cmd === "desks.answer_comms").at(-1)).toEqual({ desk: "local", cmd: "desks.answer_comms", params: { deskId: "grizzly", allow } });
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
			handlers.snapshot([{ kind: "desk_link", id: "desk_link:grizzly", deskId: "grizzly", name: "grizzly", paused: true, askedAt: 7 }]);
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
	await act(async () => room!.event({ kind: "desk_link", id: "desk_link:grizzly", deskId: "grizzly", name: "grizzly", paused: true, declinedAt: 9 }));
	expect(seen).toEqual([]);
	expect(asked).toEqual([]);
	await act(async () => root.unmount());
});
