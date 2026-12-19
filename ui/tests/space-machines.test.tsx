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

/** Hosted computers folded into each desk's expandable row in Space & Devices. */
async function panel() {
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { wireFor, replaceDesks, setActiveDesk, allDesks, LOCAL_DESK } = await import("../src/desks");
	const { HostedRows, useSpaceComputers } = await import("../src/components/SpaceMachines");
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
		],
		hosted: [],
	};
	const server: SpaceComputers = { ...device, here: "server", offering: true, hosted: [{ workload: "hosted", controller: "studio", running: true, paused: false }] };
	const list: SpaceMembersAnswer = {
		space: { id: "dfam", name: "DFAM" }, comms: true, devices: [], records: [], log: [],
		desks: device.hosts.map((h) => ({ deskId: h.id, name: h.name, self: h.id === "studio", state: "inSpace", kind: h.id === "server" ? "server" : "desktop", key: h.admission })),
	};
	const sent: { here: string; cmd: string; params: unknown }[] = [];
	for (const target of [device, server]) {
		const wire = wireFor(target === device ? LOCAL_DESK : "server");
		const stub = spyOn(wire, "command").mockImplementation((async (cmd: string, params: unknown) => {
			sent.push({ here: target.here, cmd, params });
			if (cmd === "spaces.computers") return structuredClone(target);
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
		return (
			<>
				<Group title="Studio"><HostedRows hosts={hosts} deskId="studio" where="This Mac" /></Group>
				<Group title="Powerhouse"><HostedRows hosts={hosts} deskId="server" where="Powerhouse" /></Group>
			</>
		);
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
	const rows = (label: string) => [...group(label).querySelectorAll(".set-row")].map((row) =>
		[".set-row-name", ".set-tag", ".set-value", ".set-row-detail"].map((part) => row.querySelector(part)?.textContent ?? "").filter(Boolean).join(" | "));
	return { press, writes: () => sent.filter((m) => m.cmd !== "spaces.computers"), sent, close, server, device, container, group, rows };
}

test("reads each desk once, draws no duplicate Computers switch, and names no teammate", async () => {
	const { writes, sent, container, group, rows, close, device } = await panel();
	expect(sent.map((m) => [m.here, m.cmd])).toEqual([["studio", "spaces.computers"], ["server", "spaces.computers"]]);
	expect("teammates" in device).toBe(false);
	expect(container.querySelector('input[role="switch"]')).toBeNull();
	expect(container.querySelector("button.picker")).toBeNull();
	expect(rows("Studio")).toEqual([]);
	expect(rows("Powerhouse")).toEqual([
		"Computer from Studio | Running",
		"Files kept | 1 | Kept here while off",
	]);
	expect(group("Powerhouse").querySelectorAll('input[role="switch"]')).toHaveLength(0);
	expect(writes()).toHaveLength(0);
	await close();
});

test("a server this window owns is stopped and resumed over its own wire", async () => {
	const { press, writes, close } = await panel();
	await press("Stop the computer from Studio on Powerhouse");
	await press("Resume the computer from Studio on Powerhouse");
	expect(writes()).toEqual([
		{ here: "server", cmd: "spaces.stopHosted", params: { workload: "hosted" } },
		{ here: "server", cmd: "spaces.resumeHosted", params: { workload: "hosted" } },
	]);
	await close();
});

test("a server answering for another Space shows no hosted rows", async () => {
	const { server, writes, close, rows } = await panel();
	server.root = "other";
	// Unmount and assert clean read — mismatched peer root yields no hosted rows.
	await close();
	expect(writes()).toHaveLength(0);
	expect(rows).toBeDefined();
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { wireFor, replaceDesks, allDesks, LOCAL_DESK } = await import("../src/desks");
	const { HostedRows, useSpaceComputers } = await import("../src/components/SpaceMachines");
	const { Group } = await import("../src/components/settings/Group");
	replaceDesks([
		{ id: LOCAL_DESK, name: "Studio", kind: "local", origin: "ws://localhost:2010", token: "studio" },
		{ id: "server", name: "Powerhouse", kind: "remote", key: "b", origin: "ws://localhost:2011", token: "server", state: "open" },
	]);
	const localView: SpaceComputers = {
		here: "studio", home: "studio", offering: false, root: "root", space: "DFAM",
		hosts: [{ id: "studio", admission: "a", state: "notShared", name: "Studio" }, { id: "server", admission: "b", state: "available", name: "Powerhouse" }],
		hosted: [],
	};
	const foreignView: SpaceComputers = { ...localView, here: "server", root: "other", offering: true, hosted: [{ workload: "w", controller: "studio", running: true, paused: false }] };
	const list: SpaceMembersAnswer = {
		space: { id: "dfam", name: "DFAM" }, comms: true, devices: [], records: [], log: [],
		desks: localView.hosts.map((h) => ({ deskId: h.id, name: h.name, self: h.id === "studio", state: "inSpace", kind: h.id === "server" ? "server" : "desktop", key: h.admission })),
	};
	const s1 = spyOn(wireFor(LOCAL_DESK), "command").mockResolvedValue(localView as never);
	const s2 = spyOn(wireFor("server"), "command").mockResolvedValue(foreignView as never);
	restore.push(() => s1.mockRestore(), () => s2.mockRestore());
	const box = document.createElement("div");
	document.body.append(box);
	const root = createRoot(box);
	function Probe() {
		const hosts = useSpaceComputers(list, allDesks());
		return <Group title="Powerhouse"><HostedRows hosts={hosts} deskId="server" where="Powerhouse" /></Group>;
	}
	await act(async () => root.render(<Probe />));
	expect(box.querySelectorAll(".set-row")).toHaveLength(0);
	await act(async () => root.unmount());
});
