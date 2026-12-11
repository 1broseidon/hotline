import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { Persona, SessionInfo } from "../src/generated/contract";
import type { RosterEntry } from "../src/wire";
import { installDom } from "./dom";

// Rendering needs the shell's platform and motion preference, not a live desk.
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { Teammate } = await import("../src/components/Teammate");
const { MenuPageView } = await import("../src/components/MenuPages");
const { wire } = await import("../src/wire");
const { replaceDesks, wireFor } = await import("../src/desks");

// Goldie runs on Claude Code and is not running: her row carries the modes
// her agent last offered here, her own choice current. The mode is chosen
// on the Agent page, under the effort (owner, 2026-12-09), not in Settings.
const goldie: Persona = {
	id: "goldie", name: "Goldie", goal: "", backendId: "claude-acp", cwd: "/work/goldie", modeId: "bypassPermissions",
	mcpPolicy: { mode: "none", serverIds: [] }, skillPolicy: { mode: "none", names: [] },
	backgroundWork: false, sessionCheckpoints: [], createdAt: 1, updatedAt: 1,
};
const resting: SessionInfo = {
	personaId: "goldie", state: "idle", contextRestored: false, models: [], configs: [], slashCommands: [],
	modes: [
		{ id: "default", name: "Manual" },
		{ id: "plan", name: "Plan" },
		{ id: "bypassPermissions", name: "Bypass permissions" },
	],
	currentModeId: "bypassPermissions",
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
let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let restores: (() => void)[];
let teardown: () => Promise<void>;

beforeEach(async () => {
	restores = [];
	({ teardown } = installDom({ ResizeObserver: NoResize }));
	replaceDesks([{ id: "local", name: "This computer", kind: "local", origin: "", token: "" }]);
	calls = [];
	const connection = wireFor("local");
	const subscription = spyOn(connection, "subscribe").mockImplementation((_target, handlers) => {
		let cancelled = false;
		queueMicrotask(() => { if (!cancelled) handlers.snapshot([]); });
		return () => { cancelled = true; };
	});
	restores.push(() => subscription.mockRestore());
	const command = spyOn(connection, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
		calls.push({ cmd, params });
		if (cmd === "plan.refresh") return null;
		if (cmd === "session.set_mode") return { ...resting, currentModeId: params["modeId"] };
		if (cmd === "backends.list") return [{ id: "claude-acp", name: "Claude Code", description: "" }];
		throw new Error(`Not in this test: ${cmd}`);
	}) as typeof wire.command);
	restores.push(() => command.mockRestore());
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

const row = (info: SessionInfo): RosterEntry => ({ persona: goldie, session: info, waiting: false, drawing: false });
async function mountAgentPage(info: SessionInfo) {
	await act(async () => {
		root.render(
			<MenuPageView page={{ kind: "model" }} entry={row(info)} roster={[row(info)]} jobs={[]} models={[]} onPage={() => {}} onBack={() => {}} onSaid={() => {}} onProviders={() => {}}
				onOpenThread={() => {}} onOpenTeammateThread={() => {}} onFollowUp={() => {}} onGoToCard={() => {}} onAskLoop={() => {}} onDeleted={() => {}} />,
		);
	});
	await act(async () => {
		await new Promise((resolve) => setTimeout(resolve, 0));
	});
}
async function mountSettings() {
	await act(async () => {
		root.render(<Teammate persona={goldie} jobs={[]} roster={[]} onSection={() => {}} onOpenInbox={() => {}} onDeleted={() => {}} />);
	});
}

const modePicker = () => container.querySelector<HTMLButtonElement>('button[aria-label="Mode"]');

test("a resting harness teammate's remembered modes are chosen from on the Agent page, in a picker's menu, and a choice is sent once", async () => {
	await mountAgentPage(resting);
	// Opening the page asks the core to look at the agent when it is due.
	expect(calls.filter((call) => call.cmd === "plan.refresh")).toEqual([{ cmd: "plan.refresh", params: { personaId: "goldie" } }]);
	expect(container.querySelector(".agent-permissions .menu-label")?.textContent).toBe("Permissions");
	const picker = modePicker();
	if (!picker) throw new Error("No mode picker");
	expect(picker.title).toBe("Bypass permissions");
	expect(picker.disabled).toBe(false);
	await act(async () => picker.click());
	const plan = [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((item) => item.textContent?.includes("Plan"));
	if (!plan) throw new Error("No Plan in the menu");
	await act(async () => plan.click());
	expect(calls.filter((call) => call.cmd === "session.set_mode")).toEqual([
		{ cmd: "session.set_mode", params: { personaId: "goldie", modeId: "plan" } },
	]);
});

test("an agent that has offered no modes here has no Permissions on the Agent page", async () => {
	const { currentModeId: _mode, modeLabel: _label, ...plain } = resting;
	await mountAgentPage({ ...plain, modes: [] });
	expect(modePicker()).toBeNull();
	expect(container.querySelector(".agent-permissions")).toBeNull();
	expect(container.textContent).not.toContain("Runtime mode");
	expect(container.textContent).not.toContain("Managed by");
});

test("Settings no longer has the mode, nor who manages the agent's access: the Agent page is its one place", async () => {
	await mountSettings();
	expect(modePicker()).toBeNull();
	expect(container.textContent).not.toContain("Managed by");
	expect(container.textContent).not.toContain("Whole machine");
	expect(container.textContent).toContain("Background work");
});
