import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { HomePlan, HomeStatus, SpaceMembersAnswer } from "../src/generated/contract";
import { installDom } from "./dom";

let teardown: () => Promise<void>;
const restore: (() => void)[] = [];
beforeEach(() => { ({ teardown } = installDom()); });
afterEach(async () => {
	for (const fn of restore.splice(0)) fn();
	(await import("../src/desks")).replaceDesks([]);
	await teardown();
});

async function panel(start: HomeStatus["phase"] = "original", foreign = false, mode: "normal" | "collision" | "pending" | "companion" | "member" = "normal") {
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { wireFor, replaceDesks, setActiveDesk, allDesks, LOCAL_DESK } = await import("../src/desks");
	const { SpaceHome } = await import("../src/components/SpaceHome");
	replaceDesks([
		{ id: LOCAL_DESK, name: "Studio", kind: "local", origin: "ws://localhost:2010", token: "studio" },
		{ id: "server", name: "Powerhouse", kind: "remote", paired: mode !== "member", key: (mode === "collision" || (mode === "pending" && start === "preparing")) ? "different" : "b", origin: "ws://localhost:2011", token: "server", state: "open" },
		{ id: "other", name: "Work", kind: "remote", origin: "ws://localhost:2012", token: "work", state: "open" },
	]);
	setActiveDesk("other");
	const list: SpaceMembersAnswer = {
		space: { id: "dfam", name: "DFAM" }, comms: true, devices: [], records: [], log: [],
		desks: [
			{ deskId: "studio", name: "Mac Studio", self: true, state: "inSpace", kind: "desktop", key: "a" },
			{ deskId: "server", name: "Powerhouse", self: false, state: "inSpace", kind: "server", key: "b" },
		],
	};
	const plan: HomePlan = {
		id: "move", root: "a", from: { desk: "studio", admission: "a" }, to: { desk: "server", admission: "b" },
		digest: "digest", bytes: 1200, teammates: ["Ada"], messages: 14, memories: 1, schedules: 2, background: 1,
	};
	if (mode === "pending") plan.selection = { space: list.space.id, owner: "studio", agents: [], ids: ["ada"], parents: [null], running: [], resume: false };
	const status: HomeStatus = {
		here: "studio", home: start === "committed" ? null : "studio", root: "a", phase: start,
		servers: [plan.to], backup: null, plan: start === "original" ? null : plan,
	};
	const log: { id: string; cmd: string; params: unknown }[] = [];
	for (const id of [LOCAL_DESK, "server", "other"]) {
		const wire = wireFor(id);
		const can = spyOn(wire, "can").mockImplementation((name) => mode !== "companion" && ["teammateMove", "deskInvitations"].includes(name));
		const open = spyOn(wire, "onConnection").mockImplementation((listener) => { listener("open"); return () => {}; });
		restore.push(() => can.mockRestore(), () => open.mockRestore());
		const stub = spyOn(wire, "command").mockImplementation((async (cmd: string, params: unknown) => {
			log.push({ id, cmd, params });
			if (cmd === "spaces.finishHome" && mode === "collision") throw new Error("This desk did not approve the move.");
			if (cmd === "spaces.move") {
				const step = (params as { action: { step: string } }).action.step;
				if (step === "status") return id === "server" ? { ...status, phase: "preparing" } : status;
				return "ok";
			}
			if (cmd === "spaces.previewHome") return plan;
			if (cmd === "spaces.computers") return { here: id, root: "a", home: "studio", hosts: [
				{ id: "studio", admission: "a" }, { id: "server", admission: foreign ? "replaced" : "b" },
			] };
			if (cmd === "spaces.allowHome") return status.plan ? "staged" : "ticket";
			if (cmd === "spaces.prepareHome") Object.assign(status, { phase: "ready", plan });
			if (cmd === "spaces.finishHome") Object.assign(status, { phase: "moved", home: "server" });
			if (cmd === "spaces.cancelHome") Object.assign(status, { phase: "original", plan: null });
			return structuredClone(status);
		}) as typeof wire.command);
		restore.push(() => stub.mockRestore());
	}
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	const { PendingMove } = await import("../src/components/MoveTeammate");
	await act(async () => root.render(mode === "pending" ? <PendingMove source={LOCAL_DESK} list={list} /> : <SpaceHome list={list} desks={allDesks()} nameOf={(d) => d.name} />));
	const button = (label: string) => [...container.querySelectorAll<HTMLButtonElement>("button, input")].find((b) => b.getAttribute("aria-label") === label || b.textContent === label);
	const press = async (label: string) => {
		const b = button(label);
		if (!b) throw new Error(`Missing ${label} in ${container.textContent}`);
		await act(async () => b.click());
	};
	const review = async () => {
		await press("Move teammates");
		await press("Review move to Powerhouse");
	};
	const close = async () => {
		await act(async () => root.unmount());
		expect(log.some((e) => e.id === "other")).toBe(false);
	};
	return { log, plan, container, button, press, review, close };
}

test("no one-way migration is started by a new install", async () => {
	const { container, log, close } = await panel();
	expect(container.textContent).toBe("");
	expect(log.map((e) => e.cmd)).toEqual(["spaces.home"]);
	await close();
});

test("a replaced server sees no teammate names and never receives an approval", async () => {
	const { log, press, container, close } = await panel("ready", true);
	await press("Resume background work");
	await press("Move teammates");
	expect(container.textContent).toContain("A desk changed");
	expect(log.filter((e) => e.id === "server").map((e) => e.cmd)).toEqual(["spaces.computers"]);
	expect(log.some((e) => e.cmd === "spaces.finishHome")).toBe(false);
	await close();
});

test("a reopened prepared transfer may be discarded without starting a new job", async () => {
	const { press, log, close } = await panel("ready");
	await press("Cancel");
	expect(log.map((e) => e.cmd)).toEqual(["spaces.home", "spaces.cancelHome"]);
	await close();
});

test("an interrupted copy cannot silently become a commitment", async () => {
	const { press, button, log, close } = await panel("preparing");
	expect(button("Move teammates")).toBeUndefined();
	await press("Discard copy");
	expect(log.at(-1)?.cmd).toBe("spaces.cancelHome");
	await close();
});

test("after retirement the only action is to resume the same transfer", async () => {
	const { press, button, log, close, plan } = await panel("committed");
	expect(button("Cancel")).toBeUndefined();
	await press("Resume");
	expect(log.map((e) => e.cmd)).toEqual(["spaces.home", "spaces.finishHome"]);
	expect(log.at(-1)?.params).toEqual({ transfer: plan.id, resumeBackground: false });
	await close();
});

test("a denied committed retry never queries a different key under the server id", async () => {
	const { press, button, log, close } = await panel("committed", false, "collision");
	await press("Resume");
	await press("Resume");
	expect(log.filter((event) => event.id === "server")).toEqual([]);
	expect(button("Resume")?.disabled).toBe(true);
	await close();
});

test("a server without a desktop owner seat receives no approval query", async () => {
	const { press, log, close } = await panel("ready", false, "companion");
	await press("Resume background work");
	await press("Move teammates");
	expect(log.filter((event) => event.id === "server")).toEqual([]);
	await close();
});

test("an unpaired Space member with deskInvitations receives no approval query", async () => {
	const { press, log, close } = await panel("ready", false, "member");
	await press("Resume background work");
	await press("Move teammates");
	expect(log.filter((event) => event.id === "server")).toEqual([]);
	await close();
});

test("Devices recovers a committed move through its server while chat is in another Space", async () => {
	const { press, log, close } = await panel("committed", false, "pending");
	await press("Resume");
	expect(log.filter((event) => event.id === "server").map((event) => event.cmd)).toEqual(["spaces.move", "spaces.computers", "spaces.move"]);
	expect(log.find((event) => event.id === "server" && event.cmd === "spaces.move" && (event.params as { action: { step: string } }).action.step === "approve")).toBeDefined();
	await close();
});

test("an interrupted selection can be discarded locally even with a different server at that id", async () => {
	const { press, log, close } = await panel("preparing", false, "pending");
	await press("Discard");
	expect(log.some((event) => event.id === "server")).toBe(false);
	expect(log.some((event) => event.cmd === "spaces.move" && (event.params as { action: { step: string } }).action.step === "cancel")).toBe(true);
	await close();
});
