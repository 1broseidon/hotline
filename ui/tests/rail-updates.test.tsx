import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { HarnessUpdate, HarnessUpdates } from "../src/generated/contract";
import type { UpdateStatus } from "../src/native";
import type { RosterEntry, Wire } from "../src/wire";
import { installDom } from "./dom";

// Loading the window's modules reads the platform before any test has a DOM.
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false, addEventListener() {} }) } });
const native = await import("../src/native");
const { replaceDesks, wireFor } = await import("../src/desks");
const { RailUpdates, useRailUpdates } = await import("../src/components/RailUpdates");
const { FlushChrome } = await import("../src/ui/Titlebar");
const { countWords, forgetHarnesses, namesWords, noticeRows, noticeShown, whenIdle } = await import("../src/updates");

let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
let restores: (() => void)[];
let status: UpdateStatus;
let emit: (status: UpdateStatus) => void;
let listed: HarnessUpdates;
let answer: (backendId: string) => Promise<HarnessUpdate>;
let sent: { cmd: string; params: unknown }[];
let asked: string[];
let connect: (state: "connecting" | "open") => void;

const hotline = (patch: Partial<UpdateStatus> = {}): UpdateStatus => ({
	current: "0.50.0",
	track: "stable",
	available: { version: "0.50.1", notes: "" },
	checkedAt: 1,
	phase: "idle",
	downloaded: 0,
	total: null,
	error: null,
	disabledReason: null,
	...patch,
});
const claude: HarnessUpdate = { backendId: "claude-acp", name: "Claude Code", state: "available", version: "2.1.3", latest: "2.1.6", canUpdate: true };
const codex: HarnessUpdate = { backendId: "codex-acp", name: "Codex", state: "upToDate", version: "0.5.0", canUpdate: false };
const gemini: HarnessUpdate = { backendId: "gemini", name: "Gemini CLI", state: "available", version: "0.9.0", latest: "0.10.0", canUpdate: true };

const teammate = (name: string, backendId: string, state = "idle") =>
	({ persona: { id: name.toLowerCase(), name, goal: "", backendId }, session: { personaId: name.toLowerCase(), state }, waiting: false, drawing: false }) as unknown as RosterEntry;
const team = (working: string[] = []) => [
	teammate("Goldie", "claude-acp", working.includes("Goldie") ? "thinking" : "idle"),
	teammate("Huck", "claude-acp", working.includes("Huck") ? "thinking" : "idle"),
	teammate("Quill", "codex-acp", working.includes("Quill") ? "thinking" : "idle"),
];

beforeEach(async () => {
	({ teardown } = installDom());
	replaceDesks([{ id: "local", name: "This computer", kind: "local", origin: "", token: "" }]);
	forgetHarnesses();
	status = hotline();
	emit = () => {};
	listed = { harnesses: [claude, codex, gemini], checkedAt: Date.now() };
	answer = async () => ({ ...claude, state: "updated", version: "2.1.6", canUpdate: false, detail: "Claude Code is 2.1.6. A teammate on it gets it at its next start." });
	sent = [];
	asked = [];
	const spies = [
		spyOn(native, "watchUpdates").mockImplementation((onChange) => {
			emit = onChange;
			onChange(status);
			return () => {};
		}),
		spyOn(native, "downloadUpdate").mockImplementation(async (version) => {
			asked.push(`download ${version}`);
		}),
		spyOn(native, "restartUpdate").mockImplementation(async () => {
			asked.push("restart");
		}),
		spyOn(native, "cancelUpdate").mockImplementation(async () => {
			asked.push("cancel");
		}),
		spyOn(wireFor("local"), "onConnection").mockImplementation((watcher) => {
			connect = watcher;
			watcher("open");
			return () => {};
		}),
		spyOn(wireFor("local"), "command").mockImplementation((async (cmd: string, params: { backendId: string }) => {
			sent.push({ cmd, params });
			if (cmd === "harness.updates" || cmd === "harness.updates.check") return listed;
			if (cmd === "harness.update") return answer(params.backendId);
			throw new Error(`Not in this test: ${cmd}`);
		}) as Wire["command"]),
	];
	restores = spies.map((spy) => () => spy.mockRestore());
	act = (await import("react")).act;
	const { createRoot } = await import("react-dom/client");
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	for (const restore of restores) restore();
	replaceDesks([]);
	container.remove();
	await teardown();
});

/** The rail's foot and the title bar's key, as App wires them. */
function Window({ roster, compact = false, railOpen = true }: { roster: RosterEntry[]; compact?: boolean; railOpen?: boolean }) {
	const model = useRailUpdates(true, "local", roster, roster);
	return (
		<>
			<FlushChrome rail={{ open: railOpen, onToggle() {}, updates: model.shown ? model.count : 0 }} width={240} search={null} />
			{railOpen && (
				<nav className="rail">
					<RailUpdates model={model} compact={compact} />
				</nav>
			)}
		</>
	);
}

const mount = async (props: { roster?: RosterEntry[]; compact?: boolean; railOpen?: boolean } = {}) => {
	await act(async () => root.render(<Window roster={props.roster ?? team()} {...props} />));
	await act(async () => {});
};
const notice = () => container.querySelector<HTMLElement>('section[aria-label="Updates"]');
const line = () => container.querySelector<HTMLButtonElement>(".rail-updates-toggle")!;
const row = (name: string) => container.querySelector<HTMLElement>(`li[aria-label="${name}"]`)!;
const button = (scope: Element, label: string) => [...scope.querySelectorAll("button")].find((one) => one.textContent === label);

test("folded by default: one line with the count, a chevron to open and Not now", async () => {
	localStorage.removeItem("hotline.updates.open");
	await mount();
	expect(line().textContent).toBe("2 updates available");
	expect(line().getAttribute("aria-expanded")).toBe("false");
	expect(container.querySelector(".rail-updates-chevron")).not.toBeNull();
	expect(container.querySelector('[aria-label="Not now"]')?.getAttribute("title")).toBe("Not now");
	expect(container.querySelector(".rail-updates-list")).toBeNull();
	// Gemini is behind but no teammate uses it, and Codex is current: neither counts.
	expect(countWords(1)).toBe("1 update available");
	expect(countWords(2)).toBe("2 updates available");
});

test("the line opens the list: Hotline with its versions, each agent behind with who uses it; open is remembered", async () => {
	localStorage.removeItem("hotline.updates.open");
	await mount();
	await act(async () => line().click());
	expect(notice()!.hasAttribute("data-open")).toBe(true);
	expect(row("Hotline 0.50.1").textContent).toContain("0.50.0 → 0.50.1");
	expect(button(row("Hotline 0.50.1"), "Update")).toBeDefined();
	expect(row("Claude Code").textContent).toContain("2.1.3 → 2.1.6");
	expect(row("Claude Code").textContent).toContain("Used by Goldie, Huck");
	expect(button(row("Claude Code"), "Update")).toBeDefined();
	expect(container.querySelector('li[aria-label="Codex"]')).toBeNull();
	expect(container.querySelector('li[aria-label="Gemini CLI"]')).toBeNull();
	expect(localStorage.getItem("hotline.updates.open")).toBe("1");
	// A new window opens it as it was left, and the chevron folds it.
	await act(async () => root.render(null));
	await mount();
	expect(line().getAttribute("aria-expanded")).toBe("true");
	await act(async () => line().click());
	expect(container.querySelector(".rail-updates-list")).toBeNull();
	expect(localStorage.getItem("hotline.updates.open")).toBe("0");
});

test("Not now puts the line away until something newer is offered", async () => {
	await mount();
	await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Not now"]')!.click());
	expect(notice()).toBeNull();
	// The same offers again, from another window: still away.
	await act(async () => root.render(null));
	await mount();
	expect(notice()).toBeNull();
	// A newer Hotline brings it back.
	await act(async () => emit(hotline({ available: { version: "0.50.2", notes: "" } })));
	expect(line().textContent).toBe("2 updates available");
	const rows = noticeRows(hotline(), { updates: { harnesses: [claude] }, waiting: [], ran: [], roster: team() });
	expect(noticeShown(rows, { hotline: "0.50.1", "claude-acp": "2.1.6" }, false)).toBe(false);
	expect(noticeShown(rows, { hotline: "0.50.1", "claude-acp": "2.1.5" }, false)).toBe(true);
});

test("Hotline downloads in place, then Restart; with a teammate working it waits on them by name and can be cancelled", async () => {
	localStorage.setItem("hotline.updates.open", "1");
	await mount({ roster: team(["Goldie"]) });
	await act(async () => button(row("Hotline 0.50.1"), "Update")!.click());
	expect(asked).toEqual(["download 0.50.1"]);
	await act(async () => emit(hotline({ phase: "downloading", downloaded: 40, total: 100 })));
	expect(row("Hotline 0.50.1").textContent).toContain("Downloading… 40%");
	expect(button(row("Hotline 0.50.1"), "Cancel")).toBeDefined();
	await act(async () => emit(hotline({ phase: "ready" })));
	expect(row("Hotline 0.50.1").textContent).toContain("Downloaded");
	await act(async () => button(row("Hotline 0.50.1"), "Restart")!.click());
	expect(asked.at(-1)).toBe("restart");
	// The shell holds the restart while the room is busy; the row names who.
	await act(async () => emit(hotline({ phase: "waiting" })));
	expect(row("Hotline 0.50.1").textContent).toContain("Restarts when Goldie is idle");
	await act(async () => button(row("Hotline 0.50.1"), "Cancel")!.click());
	expect(asked.at(-1)).toBe("cancel");
	await act(async () => emit(hotline({ phase: "ready" })));
	expect(button(row("Hotline 0.50.1"), "Restart")).toBeDefined();
	expect(whenIdle("Restarts", ["Goldie", "Huck"])).toBe("Restarts when Goldie and Huck are idle");
	expect(whenIdle("Restarts", [])).toBe("Restarts when teammates are idle");
	expect(namesWords(["Goldie", "Huck", "Quill"])).toBe("Goldie, Huck and Quill");
});

test("a failed download says why in one quiet line in the row", async () => {
	localStorage.setItem("hotline.updates.open", "1");
	await mount();
	await act(async () => button(row("Hotline 0.50.1"), "Update")!.click());
	await act(async () => emit(hotline({ error: { message: "Download failed", detail: "connection reset" } })));
	expect(row("Hotline 0.50.1").querySelector("[data-failed]")?.textContent).toBe("Download failed: connection reset");
});

test("an agent's Update runs at once when its teammates are idle: Updating…, then Updated, picked up at their next start", async () => {
	localStorage.setItem("hotline.updates.open", "1");
	let finish: (row: HarnessUpdate) => void = () => {};
	answer = () => new Promise((resolve) => (finish = resolve));
	await mount();
	await act(async () => button(row("Claude Code"), "Update")!.click());
	expect(sent.at(-1)).toEqual({ cmd: "harness.update", params: { backendId: "claude-acp" } });
	expect(row("Claude Code").textContent).toContain("Updating…");
	expect(line().textContent).toBe("2 updates available");
	await act(async () => finish({ ...claude, state: "updated", version: "2.1.6", canUpdate: false, detail: "Claude Code is 2.1.6." }));
	expect(row("Claude Code").textContent).toContain("Updated");
	expect(row("Claude Code").textContent).toContain("Teammates pick it up on their next start");
	expect(button(row("Claude Code"), "Update")).toBeUndefined();
	expect(line().textContent).toBe("1 update available");
});

test("an agent's Update waits while a teammate on it works, says who, and runs when they stop", async () => {
	localStorage.setItem("hotline.updates.open", "1");
	await mount({ roster: team(["Huck"]) });
	await act(async () => button(row("Claude Code"), "Update")!.click());
	expect(sent.some((one) => one.cmd === "harness.update")).toBe(false);
	expect(row("Claude Code").textContent).toContain("Updates when Huck is idle");
	// Cancelled, it goes back to Update; asked again, it waits again.
	await act(async () => button(row("Claude Code"), "Cancel")!.click());
	expect(button(row("Claude Code"), "Update")).toBeDefined();
	await act(async () => button(row("Claude Code"), "Update")!.click());
	await mount({ roster: team() });
	expect(sent.at(-1)).toEqual({ cmd: "harness.update", params: { backendId: "claude-acp" } });
	expect(row("Claude Code").textContent).toContain("Teammates pick it up on their next start");
});

test("a refused agent update says why in the row", async () => {
	localStorage.setItem("hotline.updates.open", "1");
	answer = async () => {
		throw new Error("Updating Claude Code failed: npm exited 1.");
	};
	await mount();
	await act(async () => button(row("Claude Code"), "Update")!.click());
	expect(row("Claude Code").querySelector("[data-failed]")?.textContent).toBe("Updating Claude Code failed: npm exited 1.");
	expect(button(row("Claude Code"), "Retry")).toBeDefined();
});

test("faces only: a key with the count opens the same list beside the rail", async () => {
	await mount({ compact: true });
	const key = container.querySelector<HTMLButtonElement>(".rail-updates-key")!;
	expect(key.textContent).toBe("2");
	expect(key.getAttribute("title")).toBe("2 updates");
	expect(key.querySelector(".rail-updates-key-dot")).not.toBeNull();
	expect(container.querySelector(".rail-updates-toggle")).toBeNull();
	await act(async () => key.click());
	const card = container.querySelector<HTMLElement>(".rail-updates-beside")!;
	expect(card.getAttribute("role")).toBe("dialog");
	expect(card.querySelector('li[aria-label="Hotline 0.50.1"]')).not.toBeNull();
	expect(card.querySelector('li[aria-label="Claude Code"]')?.textContent).toContain("Used by Goldie, Huck");
	await act(async () => document.dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape" })));
	expect(container.querySelector(".rail-updates-beside")).toBeNull();
});

test("rail closed: the title bar's rail key carries a dot, its tooltip the count", async () => {
	await mount({ railOpen: false });
	const key = container.querySelector<HTMLButtonElement>('[aria-label^="Show the team"]')!;
	expect(key.getAttribute("title")).toBe("2 updates");
	expect(key.querySelector(".rail-key-dot")).not.toBeNull();
	// Put away, the dot goes with the line.
	await act(async () => root.render(null));
	localStorage.setItem("hotline.updates.notNow", JSON.stringify({ hotline: "0.50.1", "claude-acp": "2.1.6" }));
	await mount({ railOpen: false });
	expect(container.querySelector(".rail-key-dot")).toBeNull();
	expect(container.querySelector('[aria-label="Show the team"]')?.getAttribute("title")).toContain("Show the team");
});

test("in the background the window reads the desk's rows once its connection opens, and never asks for a check itself", async () => {
	await mount();
	expect(sent.map((one) => one.cmd)).toEqual(["harness.updates"]);
	// A reconnect reads them again: the desk decides whether a check is due.
	await act(async () => connect("connecting"));
	expect(sent).toHaveLength(1);
	await act(async () => connect("open"));
	expect(sent.map((one) => one.cmd)).toEqual(["harness.updates", "harness.updates"]);
	expect(sent.some((one) => one.cmd === "harness.updates.check")).toBe(false);
});
