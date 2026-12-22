import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { BackendChoice, HarnessUpdate, HarnessUpdates } from "../src/generated/contract";
import type { Wire } from "../src/wire";
import { installDom } from "./dom";

Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { DeskAgents, harnessValue } = await import("../src/components/settings/Agents");
const { replaceDesks, wireFor } = await import("../src/desks");
const { forgetHarnesses, noteHarnessRoster } = await import("../src/updates");

let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
let restore: () => void;
let sent: { cmd: string; params: unknown }[];
let listed: HarnessUpdates;
let backends: BackendChoice[];
let answer: (backendId: string) => Promise<HarnessUpdate>;

const claude: HarnessUpdate = { backendId: "claude-acp", name: "Claude Code", state: "available", version: "2.1.3", latest: "2.1.5", canUpdate: true };
const codex: HarnessUpdate = { backendId: "codex-acp", name: "Codex", state: "upToDate", version: "0.5.0", canUpdate: false };

beforeEach(async () => {
	({ teardown } = installDom());
	replaceDesks([{ id: "local", name: "This computer", kind: "local", origin: "", token: "" }]);
	forgetHarnesses();
	sent = [];
	listed = { harnesses: [claude, codex], checkedAt: 1_793_000_000_000 };
	backends = [
		{ id: "hotline", name: "Hotline Agent", description: "" },
		{ id: "codex-acp", name: "Codex", description: "", installed: true },
		{ id: "claude-acp", name: "Claude Code", description: "", installed: true },
	];
	answer = async () => ({ ...claude, state: "updated", version: "2.1.5", canUpdate: false, detail: "Claude Code is 2.1.5. A teammate on it gets it at its next start." });
	const command = spyOn(wireFor("local"), "command").mockImplementation((async (cmd: string, params: { backendId: string }) => {
		sent.push({ cmd, params });
		if (cmd === "backends.list") return backends;
		if (cmd === "harness.updates" || cmd === "harness.updates.check") return listed;
		if (cmd === "harness.update") {
			// As the desk does: its list holds the row its update answered with.
			const done = await answer(params.backendId);
			listed = { ...listed, harnesses: listed.harnesses.map((one) => (one.backendId === done.backendId ? done : one)) };
			return done;
		}
		throw new Error(`Not in this test: ${cmd}`);
	}) as Wire["command"]);
	restore = () => command.mockRestore();
	act = (await import("react")).act;
	const { createRoot } = await import("react-dom/client");
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	restore();
	container.remove();
	await teardown();
});

const mount = async () => {
	await act(async () => root.render(<DeskAgents />));
	await act(async () => {});
};
const row = (name: string) => container.querySelector(`[aria-label="${name}"]`) as HTMLElement;
const buttonIn = (scope: Element, label: string) =>
	[...scope.querySelectorAll("button")].find((button) => button.textContent === label) as HTMLButtonElement | undefined;

test("each harness is one row, and only one that is behind offers Update", async () => {
	await mount();
	// The name over its versions, behind to latest, in mono.
	expect(row("Claude Code").querySelector(".set-row-name")?.textContent).toBe("Claude Code");
	expect(row("Claude Code").textContent).toContain("2.1.3 → 2.1.5");
	expect(buttonIn(row("Claude Code"), "Update")).toBeDefined();
	expect(row("Codex").textContent).toContain("Up to date");
	expect(buttonIn(row("Codex"), "Update")).toBeUndefined();
	expect(sent.map((one) => one.cmd).filter((cmd) => cmd !== "backends.list")).toEqual(["harness.updates"]);
});

test("Update runs on the desk, shows it is running, and then says when it takes effect", async () => {
	let finish: (row: HarnessUpdate) => void = () => {};
	answer = () => new Promise((resolve) => (finish = resolve));
	await mount();
	await act(async () => buttonIn(row("Claude Code"), "Update")!.click());
	expect(row("Claude Code").textContent).toContain("Updating…");
	expect(buttonIn(row("Claude Code"), "Update")).toBeUndefined();
	expect(buttonIn(container, "Check now")!.disabled).toBe(true);
	expect(sent.at(-1)).toEqual({ cmd: "harness.update", params: { backendId: "claude-acp" } });
	await act(async () => finish({ ...claude, state: "updated", version: "2.1.5", canUpdate: false, detail: "Claude Code is 2.1.5. A teammate on it gets it at its next start." }));
	expect(row("Claude Code").querySelector(".set-row-detail")?.textContent).toBe("2.1.5");
	expect(row("Claude Code").textContent).toContain("gets it at its next start");
	expect(buttonIn(container, "Check now")!.disabled).toBe(false);
});

test("a refused update says why and keeps the row", async () => {
	answer = async () => {
		throw new Error("Claude Code is already being updated.");
	};
	await mount();
	await act(async () => buttonIn(row("Claude Code"), "Update")!.click());
	expect(row("Claude Code").textContent).toContain("Update failed");
	await act(async () => buttonIn(row("Claude Code"), "Details")!.click());
	expect(row("Claude Code").textContent).toContain("already being updated");
	expect(buttonIn(row("Claude Code"), "Update")).toBeDefined();
});

test("a legacy CLI is offered a switch to another program, not an update", async () => {
	const grok: HarnessUpdate = { backendId: "grok-build", name: "Grok Build", state: "available", version: "1.0.106", canUpdate: true, switchTo: "Grok Build 2.0" };
	listed = { harnesses: [grok], checkedAt: 1_793_000_000_000 };
	await mount();
	expect(buttonIn(row("Grok Build"), "Switch")).toBeDefined();
	expect(buttonIn(row("Grok Build"), "Update")).toBeUndefined();
	expect(row("Grok Build").textContent).not.toContain("→");
	expect(harnessValue(grok)).toBe("Switch to Grok Build 2.0");
});

test("a harness behind with no way to update it here says it is updated outside Hotline, with no Update", async () => {
	listed = { harnesses: [claude, { ...codex, state: "available", version: "0.172.0", latest: "0.174.0", canUpdate: false }], checkedAt: 1 };
	await mount();
	expect(row("Codex").textContent).toContain("0.172.0 → 0.174.0");
	expect(row("Codex").textContent).toContain("Update to 0.174.0 outside Hotline");
	expect(row("Codex").querySelector("button")).toBeNull();
	expect(buttonIn(row("Claude Code"), "Update")).toBeDefined();
});

test("a desk never checked looks at once rather than show nothing", async () => {
	listed = { harnesses: [] };
	await mount();
	expect(sent.map((one) => one.cmd)).toEqual(["harness.updates", "harness.updates.check"]);
});

test("every state reads as a few words", () => {
	const words = (state: HarnessUpdate["state"], extra: Partial<HarnessUpdate> = {}) => harnessValue({ ...codex, ...extra, state });
	expect(words("available", { canUpdate: true })).toBe("Update available");
	expect(words("available", { latest: "0.6.0", canUpdate: true })).toBe("0.6.0 is available");
	expect(words("available", { latest: "0.6.0" })).toBe("Update to 0.6.0 outside Hotline");
	expect(words("available")).toBe("Update outside Hotline");
	expect(words("unknown")).toBe("Can't tell if it's current");
	expect(words("checking")).toBe("Checking…");
	expect(words("failed")).toBe("Update failed");
});

test("each row says which teammates use the agent, and its Update waits for them to be idle", async () => {
	const teammate = (name: string, backendId: string, state: string) =>
		({ persona: { id: name.toLowerCase(), name, goal: "", backendId }, session: { personaId: name.toLowerCase(), state }, waiting: false, drawing: false }) as never;
	noteHarnessRoster("local", [teammate("Goldie", "claude-acp", "thinking"), teammate("Huck", "claude-acp", "idle"), teammate("Quill", "codex-acp", "idle")]);
	await mount();
	expect(row("Claude Code").textContent).toContain("Used by Goldie, Huck");
	expect(row("Codex").textContent).toContain("Used by Quill");
	await act(async () => buttonIn(row("Claude Code"), "Update")!.click());
	expect(row("Claude Code").textContent).toContain("Updates when Goldie is idle");
	expect(sent.some((one) => one.cmd === "harness.update")).toBe(false);
	await act(async () => noteHarnessRoster("local", [teammate("Goldie", "claude-acp", "idle"), teammate("Huck", "claude-acp", "idle")]));
	await act(async () => {});
	expect(sent.some((one) => one.cmd === "harness.update")).toBe(true);
	expect(row("Claude Code").textContent).toContain("gets it at its next start");
});

test("a finished update offers no Update even when the desk still counts a part as updatable; a stale one offers Retry", async () => {
	const { latest: _latest, ...installed } = claude;
	answer = async () => ({ ...installed, state: "updated", version: "2.1.5", canUpdate: true, detail: "Claude Code is 2.1.5. A teammate on it gets it at its next start." });
	await mount();
	await act(async () => buttonIn(row("Claude Code"), "Update")!.click());
	await act(async () => {});
	expect(row("Claude Code").textContent).toContain("Updated");
	expect(buttonIn(row("Claude Code"), "Update")).toBeUndefined();

	forgetHarnesses();
	listed = { harnesses: [claude, codex], checkedAt: 1 };
	answer = async () => ({ ...claude, state: "updated", canUpdate: true });
	await act(async () => root.render(null));
	await mount();
	await act(async () => buttonIn(row("Claude Code"), "Update")!.click());
	await act(async () => {});
	expect(row("Claude Code").textContent).toContain("Still 2.1.3 after updating");
	expect(buttonIn(row("Claude Code"), "Retry")).toBeDefined();
});
