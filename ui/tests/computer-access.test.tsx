import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { DeskAccess, DeskAlways, DeskAsk, DeskGrant, DeskOperation } from "../src/generated/contract";
import type { Handlers } from "../src/wire";
import { installDom } from "./dom";

/*
 * "Let teammates on other desks work here" (George, 2026-12-14): one switch
 * on this computer's own Devices page, one card the first time a teammate
 * asks, and a short list of whom the person answered Always allow for.
 */

const jane: DeskAlways = { id: "always-jane", deskId: "powerhouse", deskName: "Powerhouse", personaId: "jane", name: "Jane" };
const laszlo: DeskAlways = { id: "always-laszlo", deskId: "powerhouse", deskName: "Powerhouse", personaId: "laszlo", name: "Laszlo" };
const grant: DeskGrant = { id: "access", deskId: "powerhouse", deskName: "Powerhouse", personaId: "jane", name: "Jane", policy: "ask", preview: false, folder: "/Projects/Handbook", writable: false };
const edit: DeskOperation = {
	id: "one", grant: grant.id, name: "Jane", deskName: "Powerhouse", action: "edit", folder: grant.folder,
	path: "Title.swift", detail: "With\n.padding(8)", replacement: ".padding(16)", pending: true,
};
let teardown: () => Promise<void>;
let restores: (() => void)[];

beforeEach(() => { ({ teardown } = installDom()); restores = []; });
afterEach(async () => {
	for (const restore of restores.reverse()) restore();
	(await import("../src/desks")).replaceDesks([]);
	await teardown();
});

async function settings(initial: Partial<DeskAccess> = {}) {
	const { replaceDesks, setActiveDesk, wireFor, LOCAL_DESK } = await import("../src/desks");
	replaceDesks([
		{ id: LOCAL_DESK, kind: "local", name: "Studio", origin: "ws://localhost:2010", token: "studio" },
		{ id: "powerhouse", kind: "remote", state: "open", name: "Powerhouse", origin: "ws://localhost:2011", token: "remote" },
	]);
	setActiveDesk("powerhouse");
	const local = wireFor(LOCAL_DESK);
	const other = wireFor("powerhouse");
	const data: DeskAccess = { allowed: false, always: [], grants: [], recent: [], active: [], ...initial };
	let watch: Handlers<DeskOperation> | undefined;
	const sent: { cmd: string; params: unknown }[] = [];
	const localSend = spyOn(local, "command").mockImplementation((async (cmd: string, params: { allowed?: boolean; grant?: string }) => {
		if (cmd === "desks.access") return { ...data };
		if (cmd.startsWith("desks.")) sent.push({ cmd, params });
		if (cmd === "desks.work") data.allowed = params.allowed === true;
		if (cmd === "desks.revoke") {
			data.always = data.always.filter((row) => row.id !== params.grant);
			data.grants = data.grants.filter((row) => row.id !== params.grant);
		}
		return null;
	}) as typeof local.command);
	const foreign = spyOn(other, "command").mockResolvedValue(null);
	const subscribe = spyOn(local, "subscribe").mockImplementation(((target: unknown, h: Handlers<DeskOperation>) => {
		if (JSON.stringify(target) === '{"view":"computerAccess"}') watch = h;
		return () => { watch = undefined; };
	}) as typeof local.subscribe);
	restores.push(() => localSend.mockRestore(), () => foreign.mockRestore(), () => subscribe.mockRestore());
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { ComputerAccess, ComputerActivity } = await import("../src/components/ComputerAccess");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<><ComputerAccess standing="live" /><ComputerActivity /></>));
	const press = async (label: string) => {
		const button = [...document.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === label || b.textContent === label);
		if (!button) throw new Error(`Missing ${label} in ${document.body.textContent}`);
		await act(async () => button.click());
	};
	const toggle = async () => {
		const input = container.querySelector<HTMLInputElement>('[role="switch"]');
		if (!input) throw new Error("No switch");
		await act(async () => input.click());
	};
	const group = (name: string) => container.querySelector<HTMLElement>(`section[aria-label="${name}"]`);
	const show = (items: DeskOperation[]) => act(async () => watch?.snapshot(items));
	const close = async () => {
		expect(foreign.mock.calls.filter(([cmd]) => cmd.startsWith("desks."))).toHaveLength(0);
		await act(async () => root.unmount());
		expect(watch).toBeUndefined();
	};
	return { container, press, toggle, group, data, show, close, sent };
}

test("the switch is off and alone until the person turns it on, on this computer even while another desk is open", async () => {
	const { container, toggle, group, sent, close } = await settings();
	const input = container.querySelector<HTMLInputElement>('[role="switch"]');
	expect(input?.checked).toBe(false);
	expect(container.textContent).toContain("Let teammates on other desks work here");
	expect(container.textContent).toContain("They can run commands and change files on this");
	expect(container.textContent).toContain("after you allow each one.");
	// Nothing to list is no list, no activity row and no hint.
	expect(group("Always allowed")).toBeNull();
	expect(group("Project folders")).toBeNull();
	expect(container.textContent).not.toContain("Recent activity");
	expect(container.querySelectorAll(".set-foot")).toHaveLength(0);
	await toggle();
	expect(sent).toEqual([{ cmd: "desks.work", params: { allowed: true } }]);
	expect(container.querySelector<HTMLInputElement>('[role="switch"]')?.checked).toBe(true);
	expect(container.textContent).toContain("Recent activity");
	await toggle();
	expect(sent.at(-1)).toEqual({ cmd: "desks.work", params: { allowed: false } });
	await close();
});

test("Always allowed lists each teammate with its desk and Remove, and stays, dimmed, while the switch is off", async () => {
	const { container, press, toggle, group, sent, close } = await settings({ allowed: true, always: [jane, laszlo] });
	const list = group("Always allowed");
	expect([...list!.querySelectorAll(".set-row")].map((row) => row.textContent)).toEqual(["JanePowerhouseRemove", "LaszloPowerhouseRemove"]);
	expect(list!.querySelector(".set-foot")).toBeNull();
	await press("Remove Jane");
	expect(sent).toEqual([{ cmd: "desks.revoke", params: { grant: jane.id } }]);
	expect(group("Always allowed")!.textContent).not.toContain("Jane");
	await toggle();
	const kept = group("Always allowed")!;
	expect(kept.textContent).toContain("Laszlo");
	expect(kept.querySelector(".set-row")?.getAttribute("data-dim")).toBe("true");
	expect(kept.querySelector(".set-foot")?.textContent).toBe("Not allowed while the switch is off.");
	await press("Remove Laszlo");
	expect(group("Always allowed")).toBeNull();
	expect(container.querySelectorAll(".set-foot")).toHaveLength(0);
	await close();
});

test("a folder grant saved before the switch is listed by its folder with Remove, and nothing offers a new one", async () => {
	const { container, press, group, sent, close } = await settings({ grants: [{ ...grant, writable: true, preview: true, policy: "always" }] });
	const folders = group("Project folders")!;
	expect(folders.querySelector(".set-row")?.textContent).toBe("HandbookJane · PowerhouseRead and edit · Previews · Always allowedRemove");
	expect(container.textContent).not.toContain("Give a teammate access");
	expect(container.textContent).not.toContain("Change access");
	await press("Remove Handbook");
	expect(sent).toEqual([{ cmd: "desks.revoke", params: { grant: grant.id } }]);
	expect(group("Project folders")).toBeNull();
	await close();
});

test("recent activity says who did what, a command without its words and a file by its folder", async () => {
	const at = Date.UTC(2026, 11, 14, 9, 30);
	const { container, press, close } = await settings({
		allowed: true,
		recent: [
			{ id: "r1", name: "Laszlo", deskName: "Powerhouse", folder: null, action: "run", state: "done", at },
			{ id: "r2", name: "Laszlo", deskName: "Powerhouse", folder: null, action: "edit", state: "uncertain", at },
			{ id: "r3", name: "Jane", deskName: "Powerhouse", folder: "/Projects/Handbook", action: "read", state: "denied", at },
		],
	});
	await press("Show");
	const rows = [...container.querySelectorAll('.set-row[data-kid="true"]')].map((row) => row.textContent ?? "");
	expect(rows[0]).toContain("Laszlo · Ran a command");
	expect(rows[0]).toContain("Completed");
	expect(rows[1]).toContain("Laszlo · Edited the home folder");
	expect(rows[1]).toContain("Check the result");
	expect(rows[2]).toContain("Jane · Read Handbook");
	expect(rows[2]).toContain("Not allowed");
	await close();
});

test("a running command shows on this computer with Stop, and a folder grant's question keeps both answers", async () => {
	const { show, close, press, container, sent } = await settings({ grants: [grant] });
	await show([{ id: "run", grant: "work", name: "Laszlo", deskName: "Powerhouse", action: "run", folder: "", path: "", detail: "make test", replacement: null, pending: false }]);
	const aside = container.querySelector("aside")!;
	expect(aside.textContent).toContain("Run a command");
	expect(aside.querySelector("pre")?.textContent).toBe("make test");
	await press("Stop");
	await show([{ ...edit, path: "report\u202Etxt.swift" }]);
	expect(container.textContent).toContain("report⟨U+202E⟩txt.swift");
	expect([...container.querySelectorAll("pre")].map((one) => one.textContent)).toEqual([edit.detail, edit.replacement ?? ""]);
	await press("Allow once");
	await show([{ ...edit, id: "two" }]);
	await press("Decline");
	expect(sent).toEqual([
		{ cmd: "desks.stop", params: { operation: "run" } },
		{ cmd: "desks.decide", params: { operation: "one", allow: true } },
		{ cmd: "desks.decide", params: { operation: "two", allow: false } },
	]);
	await show([]);
	expect(container.querySelector("aside")).toBeNull();
	await close();
});

const ask: DeskAsk = { id: "op-1", deskId: "powerhouse", personaId: "laszlo", name: "Laszlo", deskName: "Powerhouse", action: "run", text: "git status", more: 0, at: 5 };

test("the card says who wants to work where, shows the command, and each key answers on the desk it is about", async () => {
	const { wireFor, replaceDesks } = await import("../src/desks");
	replaceDesks([{ id: "studio", kind: "remote", state: "open", name: "Mac Studio", origin: "ws://localhost:2012", token: "studio" }]);
	const studio = wireFor("studio");
	const sent: { cmd: string; params: unknown }[] = [];
	const command = spyOn(studio, "command").mockImplementation((async (cmd: string, params: unknown) => {
		sent.push({ cmd, params });
		return null;
	}) as typeof studio.command);
	restores.push(() => command.mockRestore());
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { WorkAskCard } = await import("../src/components/WorkAskCard");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	const keys = [["Deny", "deny"], ["Allow once", "once"], ["Always allow", "always"]] as const;
	for (const [index, [words, answer]] of keys.entries()) {
		const one = { on: "studio", ask: { ...ask, id: `op-${index}`, more: index }, key: `studio\u0000desk-ask:op-${index}`, ts: 5 };
		await act(async () => root.render(<WorkAskCard key={one.key} ask={one} desk="Mac Studio" />));
		expect(container.querySelector(".ask-headline")?.textContent).toBe("Laszlo on Powerhouse wants to work on Mac Studio");
		expect(container.querySelector(".ask-command .selectable")?.textContent).toBe("git status");
		expect([...container.querySelectorAll("button")].map((key) => key.textContent)).toEqual(["Deny", "Allow once", "Always allow"]);
		expect(container.querySelector(".ask-more")?.textContent).toBe([undefined, "1 more is waiting", "2 more are waiting"][index]);
		const button = [...container.querySelectorAll("button")].find((key) => key.textContent === words);
		await act(async () => button!.click());
		await act(async () => new Promise((done) => setTimeout(done, 0)));
		expect(sent.at(-1)).toEqual({ cmd: "desks.answer", params: { ask: `op-${index}`, answer } });
	}
	// A file shows its action in place of the prompt, and a name cannot reorder the line.
	const file = { on: "studio", ask: { ...ask, action: "read", text: "notes\u202Etxt.md" }, key: "studio\u0000desk-ask:file", ts: 6 };
	await act(async () => root.render(<WorkAskCard key={file.key} ask={file} desk="Mac Studio" />));
	expect(container.querySelector(".ask-prompt")?.textContent).toBe("Read");
	expect(container.querySelector(".ask-command .selectable")?.textContent).toBe("notes⟨U+202E⟩txt.md");
	await act(async () => root.unmount());
});

test("cards are read only from desks whose seat may answer them, and go when the desk does", async () => {
	const { replaceDesks, wireFor, LOCAL_DESK } = await import("../src/desks");
	const desks = [
		{ id: LOCAL_DESK, kind: "local" as const, name: "Studio", origin: "ws://localhost:2010", token: "studio" },
		{ id: "powerhouse", kind: "remote" as const, state: "open" as const, name: "Powerhouse", origin: "ws://localhost:2011", token: "remote" },
	];
	replaceDesks(desks);
	const spaces = await import("../src/spaces");
	const inSpace = spyOn(spaces, "spaceDesks").mockReturnValue(desks);
	restores.push(() => inSpace.mockRestore());
	const watching = new Map<string, Handlers<DeskAsk>>();
	const connections = new Map<string, (state: "open" | "closed") => void>();
	// This window's own desk may answer; on Powerhouse it holds a companion's seat.
	for (const { id } of desks) {
		const wire = wireFor(id);
		const can = spyOn(wire, "can").mockImplementation((name: string) => name === "deskAsks" && id === LOCAL_DESK);
		const onConnection = spyOn(wire, "onConnection").mockImplementation(((watcher: (state: "open" | "closed") => void) => {
			connections.set(id, watcher);
			watcher("open");
			return () => {};
		}) as typeof wire.onConnection);
		const subscribe = spyOn(wire, "subscribe").mockImplementation(((target: unknown, handlers: Handlers<DeskAsk>) => {
			if (JSON.stringify(target) === '{"view":"deskAsks"}') watching.set(id, handlers);
			return () => {};
		}) as typeof wire.subscribe);
		restores.push(() => can.mockRestore(), () => onConnection.mockRestore(), () => subscribe.mockRestore());
	}
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { useWorkAsks } = await import("../src/deskWork");
	let seen: string[] = [];
	function Probe() {
		seen = useWorkAsks([LOCAL_DESK, "powerhouse"]).map((one) => `${one.ask.name}@${one.on}`);
		return null;
	}
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<Probe />));
	expect([...watching.keys()]).toEqual([LOCAL_DESK]);
	await act(async () => watching.get(LOCAL_DESK)!.snapshot([ask]));
	expect(seen).toEqual([`Laszlo@${LOCAL_DESK}`]);
	await act(async () => connections.get(LOCAL_DESK)!("closed"));
	expect(seen).toEqual([]);
	await act(async () => root.unmount());
});
