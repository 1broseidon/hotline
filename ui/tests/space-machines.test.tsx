import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { SpaceComputers, SpaceMembersAnswer } from "../src/generated/contract";
import { installDom } from "./dom";

let teardown: () => Promise<void>;
const restore: (() => void)[] = [];
beforeEach(() => { ({ teardown } = installDom()); });
afterEach(async () => {
	for (const fn of restore.splice(0)) fn();
	(await import("../src/desks")).replaceDesks([]);
	await teardown();
});

async function panel() {
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { wireFor, replaceDesks, setActiveDesk, allDesks, LOCAL_DESK } = await import("../src/desks");
	const { SpaceMachines } = await import("../src/components/SpaceMachines");
	replaceDesks([
		{ id: LOCAL_DESK, name: "Studio", kind: "local", origin: "ws://localhost:2010", token: "studio" },
		{ id: "server", name: "Powerhouse", kind: "remote", origin: "ws://localhost:2011", token: "server", state: "open" },
		{ id: "other", name: "Work", kind: "remote", origin: "ws://localhost:2012", token: "work", state: "open" },
	]);
	setActiveDesk("other");
	const device: SpaceComputers = {
		here: "studio", home: "studio", offering: false, root: "root", space: "DFAM",
		hosts: [
			{ id: "studio", admission: "a", state: "notShared", name: "Studio" },
			{ id: "server", admission: "b", state: "available", name: "Powerhouse" },
			{ id: "mini", admission: "c", state: "offline", name: "Mini" },
		],
		hosted: [],
		teammates: [
			{ id: "jane", name: "Jane", workload: null, enabled: false, reason: null, pin: null, host: null, own: false },
			{ id: "lucy", name: "Lucy", workload: "disk", enabled: true, reason: "Waiting for the assigned desk to reconnect.", pin: "mini", host: "mini", own: false },
		],
	};
	const server: SpaceComputers = { ...device, here: "server", offering: true, hosted: [{ workload: "hosted", name: "Ada", running: true, paused: false }], teammates: [] };
	const list: SpaceMembersAnswer = {
		space: { id: "dfam", name: "DFAM" }, comms: true, devices: [], records: [], log: [],
		desks: device.hosts.map((h) => ({ deskId: h.id, name: h.name, self: h.id === "studio", state: h.state === "offline" ? "offline" : "inSpace", kind: h.id === "server" ? "server" : "desktop", key: h.admission })),
	};
	const sent: { here: string; cmd: string; params: unknown }[] = [];
	for (const target of [device, server]) {
		const wire = wireFor(target === device ? LOCAL_DESK : "server");
		const stub = spyOn(wire, "command").mockImplementation((async (cmd: string, params: unknown) => {
			sent.push({ here: target.here, cmd, params });
			if (cmd === "spaces.computers") return structuredClone(target);
			if (cmd === "spaces.stopHosted") target.hosted[0] = { workload: "hosted", name: "Ada", running: false, paused: true };
			return null;
		}) as typeof wire.command);
		restore.push(() => stub.mockRestore());
	}
	const foreign = spyOn(wireFor("other"), "command").mockResolvedValue(null);
	restore.push(() => foreign.mockRestore());
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<SpaceMachines list={list} desks={allDesks()} />));
	const press = async (label: string) => {
		const button = [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find((b) => b.textContent?.includes(label))
			?? [...document.querySelectorAll<HTMLElement>('button, input[role="switch"]')].find((b) => b.getAttribute("aria-label") === label || b.textContent === label);
		if (!button) throw new Error(`Missing ${label} in ${document.body.textContent}`);
		await act(async () => button.click());
	};
	const close = async () => {
		await act(async () => root.unmount());
		expect(foreign.mock.calls.filter(([cmd]) => cmd.startsWith("spaces."))).toHaveLength(0);
	};
	return { press, writes: () => sent.filter((m) => m.cmd !== "spaces.computers"), sent, close, server, device, container };
}

test("opening reads each desk once and writes nothing, a single placement picker, and no move once a disk is assigned", async () => {
	const { press, writes, sent, container, close } = await panel();
	// On its own page it loads as it opens: its own desk and the server it owns, asked once each, and no other.
	expect(sent.map((m) => [m.here, m.cmd])).toEqual([["studio", "spaces.computers"], ["server", "spaces.computers"]]);
	expect([...container.querySelectorAll("button")].some((b) => b.textContent === "Manage")).toBe(false);
	// Teammates stand first, then the desks that offer a computer.
	expect([...container.querySelectorAll("section")].map((g) => g.getAttribute("aria-label"))).toEqual(["Teammates", "Desks"]);
	expect(container.textContent).toContain("Waiting for the assigned desk");
	await press("Computer for Jane");
	await press("Automatic");
	expect(writes()).toEqual([{ here: "studio", cmd: "spaces.place", params: { root: "root", personaId: "jane", enabled: true } }]);
	await press("Computer for Jane");
	await press("Mini");
	expect(writes().at(-1)?.params).toEqual({ root: "root", personaId: "jane", pin: { desk: "mini", admission: "c" }, enabled: true });
	await press("Computer for Lucy");
	expect(document.querySelector('[role="menu"]')?.textContent).not.toContain("Powerhouse");
	await press("Off");
	expect(writes().at(-1)?.params).toEqual({ root: "root", personaId: "lucy", workload: "disk", enabled: false });
	await close();
});

test("offers, pause and resume follow the authenticated host while chat is on another Space", async () => {
	const { press, writes, close } = await panel();
	await press("Offer a computer on Studio");
	await press("Stop Ada on Powerhouse");
	await press("Resume Ada on Powerhouse");
	expect(writes()).toEqual([
		{ here: "studio", cmd: "spaces.offer", params: { root: "root", enabled: true } },
		{ here: "server", cmd: "spaces.stopHosted", params: { workload: "hosted" } },
		{ here: "server", cmd: "spaces.resumeHosted", params: { workload: "hosted" } },
	]);
	await close();
});

test("a server answering for another Space supplies no controls and none of its teammates", async () => {
	const { press, server, writes, close, container } = await panel();
	server.root = "other";
	server.teammates = [{ id: "laszlo", name: "Laszlo", workload: null, enabled: false, reason: null, pin: null, host: null, own: false }];
	await press("Refresh");
	expect(container.querySelector('[aria-label="Offer a computer on Powerhouse"]')).toBeNull();
	expect(container.querySelector('[aria-label="Computer for Laszlo"]')).toBeNull();
	expect(container.textContent).toContain("Teammates on Powerhouse, Mini are placed from there.");
	expect(writes()).toHaveLength(0);
	await close();
});

test("a teammate living on a server is placed by that server, on any desk the Space offers", async () => {
	const { press, server, writes, close, container } = await panel();
	server.teammates = [{ id: "laszlo", name: "Laszlo", workload: null, enabled: false, reason: null, pin: null, host: null, own: false }];
	await press("Refresh");
	const groups = [...container.querySelectorAll("section, fieldset, [role=group]")].map((g) => g.textContent ?? "");
	expect(groups.some((g) => g.includes("Laszlo") && !g.includes("Jane"))).toBe(true);
	expect(container.textContent).toContain("Teammates on Mini are placed from there.");
	await press("Computer for Laszlo");
	await press("Studio");
	expect(writes()).toEqual([{ here: "server", cmd: "spaces.place", params: { root: "root", personaId: "laszlo", pin: { desk: "studio", admission: "a" }, enabled: true } }]);
	await close();
});

test("a teammate running its own computer switches to a Space computer in one choice", async () => {
	const { press, server, writes, close, container } = await panel();
	server.teammates = [{ id: "laszlo", name: "Laszlo", workload: null, enabled: false, reason: null, pin: null, host: null, own: true }];
	await press("Refresh");
	expect(container.textContent).toContain("Its files stay on Powerhouse if you switch");
	await press("Computer for Laszlo");
	const items = [...document.querySelectorAll('[role="menuitem"]')].map((item) => item.textContent ?? "");
	expect(items[0]).toStartWith("Own computer");
	expect(items.some((item) => item.startsWith("Off"))).toBe(false);
	await press("Own computer");
	expect(writes()).toHaveLength(0);
	await press("Computer for Laszlo");
	await press("Studio");
	expect(writes()).toEqual([{ here: "server", cmd: "spaces.place", params: { root: "root", personaId: "laszlo", pin: { desk: "studio", admission: "a" }, enabled: true } }]);
	await close();
});
