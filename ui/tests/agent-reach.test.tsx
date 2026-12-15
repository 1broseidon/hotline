import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { Persona, SessionInfo } from "../src/generated/contract";
import type { RosterEntry } from "../src/wire";
import { installDom } from "./dom";

/*
 * A teammate's reach on the other desks of its Space (owner, 2026-12-14):
 * with Whole machine off it works in a folder of its own on each, with it
 * on anywhere. Hotline Agent's one switch already says so; a teammate on
 * another agent gets the same switch on its Agent page, for other desks
 * alone, while its Space has another desk.
 */

Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { MenuPageView } = await import("../src/components/MenuPages");
const { wire } = await import("../src/wire");
const { replaceDesks, wireFor } = await import("../src/desks");

const SPACE = "0d2f6a51-7c3e-4b1a-9f66-3a1c5e8b7d10";
const members = {
	space: { id: SPACE, name: "Dev Space" }, comms: true, devices: [], log: [], records: [],
	desks: [
		{ deskId: "studio", name: "Mac Studio", kind: "desktop", self: true, key: "s1", state: "inSpace" },
		{ deskId: "server", name: "Powerhouse", kind: "server", self: false, key: "p1", state: "inSpace" },
	],
};

const goldie: Persona = {
	id: "goldie", name: "Goldie", goal: "", backendId: "claude-acp", cwd: "/work/goldie", modeId: "default",
	mcpPolicy: { mode: "none", serverIds: [] }, skillPolicy: { mode: "none", names: [] },
	backgroundWork: false, sessionCheckpoints: [], createdAt: 1, updatedAt: 1,
};
const resting: SessionInfo = {
	personaId: "goldie", state: "idle", contextRestored: false, models: [], configs: [], slashCommands: [],
	modes: [{ id: "default", name: "Manual" }, { id: "plan", name: "Plan" }],
	currentModeId: "default",
	modeLabel: "Mode",
	capabilities: { activeInput: false, loadSession: false, resume: false, fork: false, mcpHttp: false, image: false, additionalDirectories: false },
};

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

type Call = { cmd: string; params: Record<string, unknown> };
let calls: Call[];
let space: unknown;
let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let restores: (() => void)[];
let teardown: () => Promise<void>;

beforeEach(async () => {
	restores = [];
	({ teardown } = installDom({ ResizeObserver: NoResize }));
	replaceDesks([{ id: "local", name: "Mac Studio", kind: "local", origin: "", token: "" }]);
	calls = [];
	space = members;
	const connection = wireFor("local");
	const subscription = spyOn(connection, "subscribe").mockImplementation((_target, handlers) => {
		queueMicrotask(() => handlers.snapshot([]));
		return () => {};
	});
	const command = spyOn(connection, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
		if (cmd === "spaces.members") return space;
		calls.push({ cmd, params });
		if (cmd === "persona.update") return { persona: { ...goldie, ...(params["patch"] as object) }, allowedSenders: [] };
		if (cmd === "backends.list") return [{ id: "claude-acp", name: "Claude Code", description: "" }];
		return null;
	}) as typeof wire.command);
	restores.push(() => subscription.mockRestore(), () => command.mockRestore());
	act = (await import("react")).act;
	const { createRoot } = await import("react-dom/client");
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	replaceDesks([]);
	for (const restore of restores.reverse()) restore();
	await teardown();
});

async function mount(persona: Persona, info: SessionInfo) {
	const row: RosterEntry = { persona, session: info, waiting: false, drawing: false };
	await act(async () => {
		root.render(
			<MenuPageView page={{ kind: "model" }} entry={row} roster={[row]} jobs={[]} models={[]} onPage={() => {}} onBack={() => {}} onSaid={() => {}} onProviders={() => {}}
				onOpenThread={() => {}} onOpenTeammateThread={() => {}} onFollowUp={() => {}} onGoToCard={() => {}} onAskLoop={() => {}} onDeleted={() => {}} />,
		);
	});
	for (let turn = 0; turn < 3; turn++) await act(async () => new Promise((done) => setTimeout(done, 0)));
}

const switches = () => [...container.querySelectorAll<HTMLLabelElement>(".agent-permissions label.group-row")];
const titles = () => switches().map((row) => row.querySelector(".group-row-title")?.textContent);
const about = async (title: string) => {
	const key = container.querySelector<HTMLButtonElement>(`button[aria-label="About ${title}"]`);
	if (!key) throw new Error(`No about for ${title} in ${container.textContent}`);
	await act(async () => key.click());
	return container.querySelector(".agent-permissions")?.textContent ?? "";
};

test("a harness teammate has its mode and one switch for how far it reaches on other desks, sent as its reach", async () => {
	await mount(goldie, resting);
	expect(container.querySelector('button[aria-label="Mode"]')).not.toBeNull();
	expect(titles()).toEqual(["Whole machine on other desks"]);
	const toggle = switches()[0]!.querySelector<HTMLInputElement>("input.switch")!;
	expect(toggle.checked).toBe(false);
	const said = await about("Whole machine on other desks");
	expect(said).toContain("Off keeps its work there in a folder of its own");
	expect(said).toContain("On this desk its access stays its mode.");
	await act(async () => toggle.click());
	await act(async () => new Promise((done) => setTimeout(done, 0)));
	expect(calls.filter((call) => call.cmd === "persona.update")).toEqual([{ cmd: "persona.update", params: { id: "goldie", patch: { reach: "machine" } } }]);
	// On, it reads on; off again is sent as the workspace.
	await mount({ ...goldie, reach: "machine" }, resting);
	const on = switches()[0]!.querySelector<HTMLInputElement>("input.switch")!;
	expect(on.checked).toBe(true);
	await act(async () => on.click());
	await act(async () => new Promise((done) => setTimeout(done, 0)));
	expect(calls.filter((call) => call.cmd === "persona.update").at(-1)).toEqual({ cmd: "persona.update", params: { id: "goldie", patch: { reach: "workspace" } } });
});

test("a harness teammate with no modes still has the switch while its Space has another desk, and nothing without one", async () => {
	const { currentModeId: _mode, modeLabel: _label, ...plain } = resting;
	await mount(goldie, { ...plain, modes: [] });
	expect(container.querySelector('button[aria-label="Mode"]')).toBeNull();
	expect(titles()).toEqual(["Whole machine on other desks"]);
	await act(async () => root.unmount());
	const { createRoot } = await import("react-dom/client");
	root = createRoot(container);
	space = { ...members, desks: members.desks.filter((desk) => desk.self) };
	await mount(goldie, { ...plain, modes: [] });
	expect(container.querySelector(".agent-permissions")).toBeNull();
});

test("Hotline Agent keeps one switch, Whole machine, whose words now cover other desks too", async () => {
	const { modeId: _mode, ...rest } = goldie;
	const ada: Persona = { ...rest, id: "ada", name: "Ada", backendId: "hotline" };
	await mount(ada, { ...resting, personaId: "ada", modes: [] });
	expect(titles()).toEqual(["Whole machine"]);
	const said = await about("Whole machine");
	expect(said).toContain("On other desks of the Space the same holds: on, it may work anywhere there; off, it works in a folder of its own on each desk.");
});
