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

/** This desk's switch and the Space's other desks, as Settings › Computers mounts them: Studio's own window, which also owns the server Powerhouse. */
async function panel() {
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { wireFor, replaceDesks, setActiveDesk, allDesks, LOCAL_DESK } = await import("../src/desks");
	const { HostRows, SpaceDesks, useSpaceComputers } = await import("../src/components/SpaceMachines");
	const { Group } = await import("../src/components/settings/Group");
	replaceDesks([
		{ id: LOCAL_DESK, name: "Studio", kind: "local", origin: "ws://localhost:2010", token: "studio" },
		{ id: "server", name: "Powerhouse", kind: "remote", key: "b", origin: "ws://localhost:2011", token: "server", state: "open" },
		{ id: "other", name: "Work", kind: "remote", origin: "ws://localhost:2012", token: "work", state: "open" },
	]);
	setActiveDesk("other");
	const device: SpaceComputers = {
		here: "studio", home: "studio", offering: false, root: "root", space: "DFAM",
		hosts: [
			{ id: "studio", admission: "a", state: "notShared", name: "Studio" },
			{ id: "server", admission: "b", state: "available", name: "Powerhouse" },
			{ id: "mini", admission: "c", state: "offline", name: "Mini" },
			{ id: "air", admission: "d", state: "occupied", name: "Air" },
			{ id: "old", admission: "e", state: "unsupported", name: "Old Mac" },
			{ id: "bare", admission: "f", state: "runtimeNeeded", name: "Bare" },
			{ id: "quiet", admission: "g", state: "notShared", name: "Quiet" },
		],
		hosted: [],
	};
	const server: SpaceComputers = { ...device, here: "server", offering: true, hosted: [{ workload: "hosted", controller: "studio", running: true, paused: false }] };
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
			if (cmd === "spaces.offer") target.offering = (params as { enabled: boolean }).enabled;
			if (cmd === "spaces.stopHosted") target.hosted[0] = { workload: "hosted", controller: "studio", running: false, paused: true };
			return null;
		}) as typeof wire.command);
		restore.push(() => stub.mockRestore());
	}
	const foreign = spyOn(wireFor("other"), "command").mockResolvedValue(null);
	restore.push(() => foreign.mockRestore());
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	function Page() {
		const hosts = useSpaceComputers(list, allDesks());
		return <><Group title="This Mac"><HostRows hosts={hosts} /></Group><SpaceDesks hosts={hosts} list={list} /></>;
	}
	await act(async () => root.render(<Page />));
	const press = async (label: string) => {
		const button = [...document.querySelectorAll<HTMLElement>('button, input[role="switch"]')].find((b) => b.getAttribute("aria-label") === label || b.textContent === label);
		if (!button) throw new Error(`Missing ${label} in ${document.body.textContent}`);
		await act(async () => button.click());
	};
	const close = async () => {
		await act(async () => root.unmount());
		expect(foreign.mock.calls.filter(([cmd]) => cmd.startsWith("spaces."))).toHaveLength(0);
	};
	const group = (label: string) => container.querySelector(`section[aria-label="${label}"]`)!;
	/** Each row of a group as its name, tag and value or detail. */
	const rows = (label: string) => [...group(label).querySelectorAll(".set-row")].map((row) =>
		[".set-row-name", ".set-tag", ".set-value", ".set-row-detail"].map((part) => row.querySelector(part)?.textContent ?? "").filter(Boolean).join(" | "));
	return { press, writes: () => sent.filter((m) => m.cmd !== "spaces.computers"), sent, close, server, device, container, group, rows };
}

test("opening reads each desk once and writes nothing, and the page names no teammate and places none", async () => {
	const { writes, sent, container, close, device } = await panel();
	// Its own desk and the server it owns, asked once each, and no other.
	expect(sent.map((m) => [m.here, m.cmd])).toEqual([["studio", "spaces.computers"], ["server", "spaces.computers"]]);
	expect([...container.querySelectorAll("section")].map((g) => g.getAttribute("aria-label"))).toEqual(["This Mac", "In DFAM"]);
	// What the desks answered holds no teammate, and the page draws no picker to place one with.
	expect("teammates" in device).toBe(false);
	expect(container.querySelector("button.picker")).toBeNull();
	expect(container.textContent).not.toContain("Automatic");
	expect(writes()).toHaveLength(0);
	await close();
});

test("this desk has one switch, off until turned on, that offers it to the Space", async () => {
	const { press, writes, group, rows, close } = await panel();
	expect(group("This Mac").querySelectorAll('input[role="switch"]')).toHaveLength(1);
	expect(group("This Mac").querySelector<HTMLInputElement>('input[role="switch"]')?.checked).toBe(false);
	expect(rows("This Mac")).toEqual(["Run teammates’ computers here | Teammates on other desks in DFAM can run their computers on this browser."]);
	await press("Run teammates’ computers here");
	expect(writes()).toEqual([{ here: "studio", cmd: "spaces.offer", params: { root: "root", enabled: true } }]);
	expect(group("This Mac").querySelector<HTMLInputElement>('input[role="switch"]')?.checked).toBe(true);
	await close();
});

test("every other desk is one row that only says how it stands", async () => {
	const { group, rows, close } = await panel();
	expect(rows("In DFAM")).toEqual([
		"Powerhouse | Server | Runs computers",
		"Computer from Studio | Running",
		"Files kept | 1 | Each computer's files stay here while it is off",
		"Mini | Desktop | Offline",
		"Air | Desktop | Runs computers · 1 running",
		"Old Mac | Desktop | Needs an update",
		"Bare | Desktop | Cannot run computers",
		"Quiet | Desktop | Not offered",
	]);
	// A desk sets its own switch. The one here is the server this window owns, which has no window of its own.
	expect([...group("In DFAM").querySelectorAll('input[role="switch"]')].map((one) => one.getAttribute("aria-label"))).toEqual(["Run teammates’ computers on Powerhouse"]);
	await close();
});

test("a server this window owns is offered, stopped and resumed over its own wire", async () => {
	const { press, writes, close } = await panel();
	await press("Stop the computer from Studio on Powerhouse");
	await press("Resume the computer from Studio on Powerhouse");
	await press("Run teammates’ computers on Powerhouse");
	expect(writes()).toEqual([
		{ here: "server", cmd: "spaces.stopHosted", params: { workload: "hosted" } },
		{ here: "server", cmd: "spaces.resumeHosted", params: { workload: "hosted" } },
		{ here: "server", cmd: "spaces.offer", params: { root: "root", enabled: false } },
	]);
	await close();
});

test("a server answering for another Space is a row like any other, with no switch", async () => {
	const { press, server, writes, close, group, rows } = await panel();
	server.root = "other";
	await press("Refresh");
	expect(group("In DFAM").querySelector('input[role="switch"]')).toBeNull();
	expect(rows("In DFAM")[0]).toBe("Powerhouse | Server | Runs computers");
	expect(writes()).toHaveLength(0);
	await close();
});
