import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { DeskRef, SpaceAsk, SpaceComing, SpacePhoneComing } from "../src/generated/contract";
import { installDom } from "./dom";

/*
 * A person comes from 0.52, which had no Spaces, with a server and another
 * desktop paired here: one page brings them along, each waits on its own row
 * until it is in, and another desktop's ask is answered over whatever is open.
 */

const SPACE = { id: "a34ff701-e4dd-4be2-b225-9d9f36ed5643", name: "Studio" };

let teardown: () => Promise<void>;
let restores: (() => void | Promise<void>)[];
let sent: { cmd: string; params: unknown }[];
let setup: { space: typeof SPACE; upgraded: boolean; coming: SpaceComing[]; asks: SpaceAsk[]; phones: SpacePhoneComing[] };

/** The computers the Space's list says are on their way in. */
let joining: DeskRef[];

beforeEach(() => {
	joining = [];
	({ teardown } = installDom());
	restores = [];
	sent = [];
	setup = { space: SPACE, upgraded: false, coming: [], asks: [], phones: [] };
});

afterEach(async () => {
	const { replaceDesks } = await import("../src/desks");
	for (const restore of restores.reverse()) await restore();
	replaceDesks([]);
	await teardown();
});

async function open(what: "setup" | "settings" | "ask") {
	const { LOCAL_DESK, replaceDesks, setActiveDesk, wireFor } = await import("../src/desks");
	const remote = (id: string, name: string, more: object = {}) =>
		({ id, name, kind: "remote" as const, key: `key-${id}`, paired: true, origin: `http://127.0.0.1/${id}`, token: id, state: "open" as const, ...more });
	replaceDesks([
		{ id: LOCAL_DESK, name: "Studio", kind: "local", origin: "http://127.0.0.1/local", token: "local" },
		remote("powerhouse", "Powerhouse", { outdated: true }),
		remote("mini", "Mini"),
		remote("attic", "Attic", { state: "unreachable" }),
	]);
	setActiveDesk(LOCAL_DESK);
	const line = wireFor(LOCAL_DESK);
	const spies = [
		spyOn(line, "onConnection").mockImplementation((watch) => { watch("open"); return () => {}; }),
		spyOn(line, "can").mockImplementation((cap) => cap === "spaceSetup"),
		spyOn(line, "command").mockImplementation((async (cmd: string, params: { ack?: string }) => {
			if (cmd === "spaces.status") return SPACE;
			if (cmd === "spaces.members" && joining.length > 0) return {
				space: SPACE, devices: [], log: [], records: [], comms: true, joining,
				desks: [{ deskId: "studio", key: "key-studio", name: "Studio", state: "inSpace", self: true, kind: "desktop" }],
			};
			if (cmd !== "spaces.setup") sent.push({ cmd, params });
			if (cmd === "spaces.answer") setup = { ...setup, asks: [] };
			if (cmd === "spaces.bring") setup = { ...setup, upgraded: false };
			if (cmd === "spaces.setup") {
				// As the desk has it: confirmed once, by choosing computers or by this.
				if (params.ack && !setup.upgraded) throw new Error("This desk’s Space changed. Check it again.");
				if (params.ack) setup = { ...setup, upgraded: false };
				return setup;
			}
			return cmd === "desks.links" ? [] : null;
		}) as typeof line.command),
	];
	for (const [id, kind] of [["powerhouse", "server"], ["mini", "desktop"], ["attic", null]] as const) {
		const other = wireFor(id);
		spies.push(
			spyOn(other, "command").mockRejectedValue(new Error("Desk only, or pair again.")) as never,
			spyOn(other, "deskKind").mockReturnValue(kind) as never,
		);
	}
	restores.push(...spies.map((spy) => () => spy.mockRestore()));
	const { refreshSpaces } = await import("../src/spaces");
	refreshSpaces();
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { SpaceSetup } = await import("../src/components/SpaceSetup");
	const { JoinAsk } = await import("../src/components/SpaceComing");
	const { DesksSection } = await import("../src/components/DesksSection");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(what === "setup" ? <SpaceSetup>Team list</SpaceSetup> : what === "ask" ? <>Team list<JoinAsk /></> : <DesksSection onAddDesk={() => {}} />));
	const settle = () => act(async () => new Promise((done) => setTimeout(done, 20)));
	await settle();
	restores.push(() => act(async () => root.unmount()));
	const row = (name: string) => [...container.querySelectorAll<HTMLElement>(".set-row")].find((one) => one.querySelector(".set-row-name")?.textContent === name);
	const says = (name: string) => row(name)?.querySelector(".set-row-detail")?.textContent;
	const press = async (words: string, within: ParentNode = document) => {
		const key = [...within.querySelectorAll("button, [role=menuitem]")].find((one) => one.textContent === words || one.getAttribute("aria-label") === words);
		if (!key) throw new Error(`No ${words}`);
		await act(async () => (key as HTMLElement).click());
		await settle();
	};
	const said = (what: string) => sent.filter((one) => one.cmd === what).map((one) => one.params);
	const chosen = () => sent.filter((one) => one.cmd === "spaces.bring").map((one) => one.params);
	return { act, container, row, says, press, settle, chosen, said };
}

const waits = (deskId: string, name: string, fields: Partial<SpaceComing>): SpaceComing => ({ deskId, name, key: `key-${deskId}`, kind: "server", state: "away", ...fields });

test("the first start after 0.52 brings the ticked computers along, each as what it is", async () => {
	setup.upgraded = true;
	const { act, container, says, press, chosen, settle } = await open("setup");
	expect(says("Powerhouse")).toBe("Server · Joins once it’s updated");
	expect(says("Mini")).toBe("Desktop · Asks there first");
	expect(says("Attic")).toBe("Joins when it’s back online");
	expect(container.textContent).toContain("If you lose a device");
	const mini = container.querySelector<HTMLInputElement>('input[aria-label="Add Mini"]')!;
	expect(mini.checked).toBe(true);
	await act(async () => mini.click());
	await settle();
	expect(container.textContent).not.toContain("If you lose a device");
	await press("Continue");
	expect(chosen()).toEqual([{ id: SPACE.id, desks: [
		{ deskId: "powerhouse", key: "key-powerhouse", kind: "server" },
		{ deskId: "attic", key: "key-attic", kind: "server" },
	] }]);
	expect(container.textContent).toBe("Team list");
});

test("nobody ticked is nobody asked", async () => {
	setup.upgraded = true;
	const { act, container, press, chosen } = await open("setup");
	for (const tick of container.querySelectorAll<HTMLInputElement>("input[type=checkbox]")) await act(async () => tick.click());
	await press("Continue");
	expect(chosen()).toEqual([]);
	expect(container.textContent).toBe("Team list");
});

const iphone: SpacePhoneComing = { id: "iphone", name: "iPhone", pairedAt: 1764763200000, sure: true, coming: false };
const unsure: SpacePhoneComing = { id: "old", name: "Laptop", pairedAt: 1764763200000, sure: false, coming: false };

test("phones come along on the same page, and one that may be a computer waits for its tick", async () => {
	Object.assign(setup, { upgraded: true, phones: [iphone, { ...iphone, id: "spare", name: "Spare" }, unsure] });
	const { act, container, says, press, said, settle } = await open("setup");
	expect(container.textContent).toContain("Your other computers and phones can join it:");
	expect(says("iPhone")).toMatch(/^Paired [^·]+$/);
	expect(says("Laptop")).toEndWith(" · Tick this only if it’s a phone");
	const tick = (name: string) => container.querySelector<HTMLInputElement>(`input[aria-label="Add ${name}"]`)!;
	expect([tick("iPhone").checked, tick("Laptop").checked]).toEqual([true, false]);
	await act(async () => tick("Spare").click());
	await settle();
	await press("Continue");
	expect(said("spaces.phones")).toEqual([{ id: SPACE.id, phones: ["iphone"] }]);
	expect(said("spaces.bring")).toHaveLength(1);
	expect(container.textContent).toBe("Team list");
});

test("a computer still to come says what it waits for, and how to update a server", async () => {
	setup.coming = [
		waits("powerhouse", "Powerhouse", { state: "update", version: "0.52.1" }),
		waits("mini", "Mini", { kind: "desktop", state: "asked" }),
		waits("attic", "Attic", {}),
	];
	const { container, says, press, chosen, row } = await open("settings");
	expect(says("Powerhouse")).toBe("On 0.52.1 · Joins once it’s updated");
	expect(says("Mini")).toBe("Say yes on Mini to finish");
	expect(says("Attic")).toBe("Joins when it’s back online");
	expect([...container.querySelectorAll(".set-row-name")].filter((one) => one.textContent === "Powerhouse")).toHaveLength(1);
	await press("How to update", row("Powerhouse"));
	expect(says("sudo hotline update")).toBe("Run this on Powerhouse");
	await press("More for Mini");
	await press("Don’t add it");
	expect(chosen()).toEqual([{ id: SPACE.id, desks: [
		{ deskId: "powerhouse", key: "key-powerhouse", kind: "server" },
		{ deskId: "attic", key: "key-attic", kind: "server" },
	] }]);
});

test("one chosen as a server that is a desktop is added as one only when the person says so", async () => {
	setup.coming = [waits("mini", "Mini", { state: "asDesktop" })];
	const { says, press, chosen } = await open("settings");
	expect(says("Mini")).toBe("This is a desktop, which gets full access");
	expect(chosen()).toEqual([]);
	await press("Add as a desktop");
	expect(chosen()).toEqual([{ id: SPACE.id, desks: [{ deskId: "mini", key: "key-mini", kind: "desktop" }] }]);
});

test("one that cannot join says why", async () => {
	setup.coming = [waits("powerhouse", "Powerhouse", { state: "refused", problem: "This Space is full." })];
	const { says } = await open("settings");
	expect(says("Powerhouse")).toBe("Couldn’t join: This Space is full.");
});

test("one left out at first is added later from its row, beside those already on their way", async () => {
	setup.coming = [waits("attic", "Attic", {})];
	const { container, press, row, chosen } = await open("settings");
	await press("Add to Studio", row("Powerhouse"));
	expect(container.querySelector('section[aria-label="Add Powerhouse to Studio"]')?.textContent).toContain("as a server?");
	await press("Add", container.querySelector('section[aria-label="Add Powerhouse to Studio"]')!);
	expect(chosen()).toEqual([{ id: SPACE.id, desks: [
		{ deskId: "attic", key: "key-attic", kind: "server" },
		{ deskId: "powerhouse", key: "key-powerhouse", kind: "server" },
	] }]);
});

test("another desktop's ask is answered over what is open, for the Space it named", async () => {
	setup.asks = [{ deskId: "mini", name: "Mini", key: "key-mini", space: { id: "b34ff701-e4dd-4be2-b225-9d9f36ed5643", name: "Home" } }];
	const { container, press } = await open("ask");
	expect(container.textContent).toContain("Team list");
	const dialog = document.querySelector('[role="dialog"]')!;
	expect(dialog.getAttribute("aria-label")).toBe("Join Home?");
	expect(dialog.textContent).toContain("Mini asks this computer into its Space");
	expect(document.activeElement).toBe(dialog);
	await press("Join", dialog);
	expect(sent.filter((one) => one.cmd === "spaces.answer").map((one) => one.params)).toEqual([
		{ deskId: "mini", key: "key-mini", id: "b34ff701-e4dd-4be2-b225-9d9f36ed5643", yes: true, phones: [] },
	]);
	expect(document.querySelector('[role="dialog"]')).toBeNull();
});

test("this desktop's phones come along with its yes, and stay with its no", async () => {
	const ask = { deskId: "mini", name: "Mini", key: "key-mini", space: { id: "b34ff701-e4dd-4be2-b225-9d9f36ed5643", name: "Home" } };
	for (const [words, phones] of [["Join", ["iphone"]], ["Don’t join", []]] as const) {
		Object.assign(setup, { asks: [ask], phones: [iphone, unsure] });
		sent = [];
		const { press, said } = await open("ask");
		const dialog = document.querySelector('[role="dialog"]')!;
		expect(dialog.textContent).toContain("Your phones can come along:");
		await press(words, dialog);
		expect(said("spaces.answer")).toMatchObject([{ yes: words === "Join", phones }]);
		for (const restore of restores.splice(0).reverse()) await restore();
	}
});

test("a window open on a desk with no member list yet still hears of an ask", async () => {
	const ticks: (() => void)[] = [];
	const every = spyOn(globalThis, "setInterval").mockImplementation(((tick: () => void) => ticks.push(tick)) as never);
	restores.push(() => every.mockRestore());
	const { act, press, settle } = await open("ask");
	expect(document.querySelector('[role="dialog"]')).toBeNull();
	setup.asks = [{ deskId: "mini", name: "Mini", key: "key-mini", space: { id: "b34ff701-e4dd-4be2-b225-9d9f36ed5643", name: "Home" } }];
	await act(async () => { for (const tick of ticks) tick(); });
	await settle();
	const dialog = document.querySelector('[role="dialog"]')!;
	expect(dialog.getAttribute("aria-label")).toBe("Join Home?");
	await press("Don’t join", dialog);
	expect(document.querySelector('[role="dialog"]')).toBeNull();
});

test("a computer still to come keeps its teammates with the Space's, and one that will not is on its own", async () => {
	joining = [{ deskId: "powerhouse", key: "key-powerhouse" }, { deskId: "attic", key: "another-key" }];
	const { act } = await open("ask");
	const { spaceDesks, switchSpace } = await import("../src/spaces");
	const { setActiveDesk } = await import("../src/desks");
	const names = () => spaceDesks().map((desk) => desk.name);
	expect(names()).toEqual(["Studio", "Powerhouse"]);
	await act(async () => setActiveDesk("powerhouse"));
	expect(names()).toEqual(["Studio", "Powerhouse"]);
	await act(async () => switchSpace("desk:mini"));
	expect(names()).toEqual(["Mini"]);
});

test("a desktop paired by 0.52 is listed as a desktop, not as a phone", async () => {
	const { phoneRows } = await import("../src/components/Phones");
	const device = (name: string, more: object = {}) => ({ id: name, name, pairedAt: 1, role: "owner" as const, publicKey: name, ...more }) as never;
	const shown = phoneRows([device("Hotline on studio"), device("Hotline desktop"), device("iPhone"), device("Hotline on tour", { kind: "phone" })], []);
	expect(shown.map((row) => row.paired?.name)).toEqual(["iPhone", "Hotline on tour"]);
});
