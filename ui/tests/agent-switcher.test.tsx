import { afterEach, beforeEach, expect, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { BackendChoice, ConfigChoice } from "../src/generated/contract";
import type { RosterEntry } from "../src/wire";
import { installDom } from "./dom";

// The Agent page of the conversation's menu (owner's design pick,
// 2026-12-08): the five first-class agents in their fixed order, Ready over
// Needs setup, the agent in use with its tick and chevron, a ready row
// pressed to switch, a quiet key where something is needed first, the rest
// of the desk's agents behind a door, and the line under the agent in use
// giving way whole parts at a time.

Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }) } });
const { replaceDesks, setActiveDesk, wireFor } = await import("../src/desks");
const agents = await import("../src/agents");

/** The desk's agents, as `backends.list` answers. */
let listed: BackendChoice[] = [];
/** How `session.set_backend` answers: at once, held until released, or refused. */
let backendAnswer: { kind: "ok" } | { kind: "hold" } | { kind: "refuse"; error: string } = { kind: "ok" };
/** What `backend.auth.poll` answers, in turn; the last again once they run out. */
let signInPolls: { state: "running" | "succeeded" | "failed"; output: string; error?: string; method?: "agent" | "terminal" | "api-key" }[] = [];
/** How `harness.setup` answers (a refusal by its words), and what `harness.setup_status` answers in turn; the last again once they run out. */
let setUpAnswer: { state: string; error?: string } | { refuse: string } = { state: "installing" };
let setUpPolls: { state: string; error?: string }[] = [{ state: "missing" }];
/** A refusal of `backend.auth.start`, by its words, or none. */
let signInRefusal: string | null = null;

class FakeCore {
	static readonly OPEN = 1;
	static all: FakeCore[] = [];
	readyState = 1;
	sent: Record<string, unknown>[] = [];
	held: (() => void)[] = [];
	onopen: (() => void) | null = null;
	onmessage: ((message: { data: string }) => void) | null = null;
	onclose: (() => void) | null = null;
	onerror: (() => void) | null = null;
	constructor(readonly url: string) {
		FakeCore.all.push(this);
		queueMicrotask(() => this.onopen?.());
	}
	reply(frame: Record<string, unknown>) {
		this.onmessage?.({ data: JSON.stringify(frame) });
	}
	send(data: string) {
		const frame = JSON.parse(data) as Record<string, unknown>;
		this.sent.push(frame);
		queueMicrotask(() => {
			if ("sub" in frame) this.reply({ sub: frame["id"], snapshot: [] });
			if (!("cmd" in frame)) return;
			if (frame["cmd"] === "session.set_backend") {
				if (backendAnswer.kind === "refuse") this.reply({ id: frame["id"], ok: false, error: backendAnswer.error });
				else if (backendAnswer.kind === "hold") this.held.push(() => this.reply({ id: frame["id"], ok: true, result: null }));
				else this.reply({ id: frame["id"], ok: true, result: null });
				return;
			}
			if (frame["cmd"] === "backend.auth.start" && signInRefusal !== null) {
				this.reply({ id: frame["id"], ok: false, error: signInRefusal });
				return;
			}
			if (frame["cmd"] === "harness.setup") {
				if ("refuse" in setUpAnswer) this.reply({ id: frame["id"], ok: false, error: setUpAnswer.refuse });
				else this.reply({ id: frame["id"], ok: true, result: { backendId: "antigravity-acp", ...setUpAnswer } });
				return;
			}
			if (frame["cmd"] === "harness.setup_status") {
				const status = setUpPolls.length > 1 ? setUpPolls.shift() : setUpPolls[0];
				this.reply({ id: frame["id"], ok: true, result: { backendId: "antigravity-acp", ...status } });
				return;
			}
			if (frame["cmd"] === "backend.auth.poll") {
				const status = signInPolls.length > 1 ? signInPolls.shift() : signInPolls[0];
				this.reply({ id: frame["id"], ok: true, result: status });
				return;
			}
			const answers: Record<string, unknown> = {
				"backend.auth.start": { id: "attempt-1" },
				"client.hello": { capabilities: ["threads2"] },
				"backends.list": listed,
				"models.efforts": { choices: [], defaultId: null },
			};
			this.reply({ id: frame["id"], ok: true, result: answers[String(frame["cmd"])] ?? null });
		});
	}
	asked(cmd: string) {
		return this.sent.filter((frame) => frame["cmd"] === cmd).map((frame) => frame["params"]);
	}
	close() {
		this.readyState = 3;
		this.onclose?.();
	}
}
const core = () => FakeCore.all[0]!;

let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

beforeEach(async () => {
	FakeCore.all = [];
	backendAnswer = { kind: "ok" };
	signInPolls = [{ state: "running", output: "" }];
	setUpAnswer = { state: "installing" };
	setUpPolls = [{ state: "missing" }];
	signInRefusal = null;
	listed = desk();
	({ teardown } = installDom({ WebSocket: FakeCore, ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } }));
	replaceDesks([{ id: "local", name: "Local", kind: "local" as const, origin: "ws://local", token: "local-key" }]);
	setActiveDesk("local");
	act = (await import("react")).act;
	container = document.createElement("div");
	document.body.append(container);
	root = (await import("react-dom/client")).createRoot(container);
	await act(async () => {
		wireFor("local").connect();
	});
});

afterEach(async () => {
	await act(async () => {
		root.unmount();
		replaceDesks([]);
	});
	await teardown();
});

const opus: ConfigChoice = { id: "opus", name: "Opus 5.5" };
const backend = (id: string, name: string, more: Partial<BackendChoice> = {}): BackendChoice => ({ id, name, description: "", ...more });
/** A desk as the mock draws it: Claude Code in use, Codex ready, Antigravity signed out, Grok Build not installed, three more behind the door. */
const desk = (): BackendChoice[] => [
	backend("hotline", "Hotline Agent"),
	backend("grok-build", "Grok Build", { unavailable: "Not installed" }),
	backend("antigravity-acp", "Google Antigravity", { signIn: true, models: [{ id: "gemini-3.5-pro", name: "Gemini 3.5 Pro" }] }),
	backend("codex-acp", "Codex", { models: [{ id: "gpt-5.5", name: "GPT-5.5" }, { id: "gpt-5.5-mini", name: "GPT-5.5 Mini" }] }),
	backend("claude-acp", "Claude Code", { models: [opus, { id: "sonnet", name: "Sonnet 5" }] }),
	backend("kimi", "Kimi CLI"),
	backend("opencode", "OpenCode"),
	backend("gemini", "Gemini CLI", { signIn: true }),
	backend("amp", "Amp", { unavailable: "Not installed" }),
	backend("corust", "Corust Agent", { unavailable: "is not published for this computer" }),
];
const roomModels: ConfigChoice[] = [{ id: "anthropic/claude-sonnet-5", name: "Sonnet 5" }];

const entry = (backendId = "claude-acp", state: RosterEntry["session"]["state"] = "idle"): RosterEntry => ({
	persona: {
		id: "mack", name: "Mack", goal: "", backendId, cwd: "/work",
		mcpPolicy: { mode: "all", serverIds: [] }, skillPolicy: { mode: "all", names: [] },
		backgroundWork: false, sessionCheckpoints: [], createdAt: 0, updatedAt: 0,
	},
	session: {
		personaId: "mack", state, contextRestored: false, models: backendId === "claude-acp" ? [opus] : [], ...(backendId === "claude-acp" ? { currentModelId: "opus" } : {}), modes: [],
		configs: [{ id: "effort", name: "Effort", category: "effort", currentId: "high", options: [{ id: "low", name: "Low" }, { id: "high", name: "High" }] }],
		slashCommands: [],
		capabilities: { activeInput: false, loadSession: false, resume: false, fork: false, mcpHttp: false, image: false, additionalDirectories: false },
	},
	waiting: false,
	drawing: false,
});

const pressed: string[] = [];
async function showList(row: RosterEntry = entry()) {
	pressed.length = 0;
	const { AgentsPage } = await import("../src/components/AgentSwitcher");
	await act(async () => {
		root.render(
			<div className="menu-pane">
				<AgentsPage entry={row} models={roomModels} onSaid={() => {}} onOpenAgent={() => pressed.push("agent")} onOthers={() => pressed.push("others")} onProviders={() => pressed.push("providers")} />
			</div>,
		);
	});
	await settle();
}
async function showOthers(row: RosterEntry = entry()) {
	const { OtherAgentsPage } = await import("../src/components/AgentSwitcher");
	await act(async () => {
		root.render(<OtherAgentsPage entry={row} models={roomModels} onSaid={() => {}} onOpenAgent={() => {}} onProviders={() => {}} />);
	});
	await settle();
}
const settle = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });
const labels = () => [...container.querySelectorAll(".menu-label")].map((one) => one.textContent);
const rows = () => [...container.querySelectorAll<HTMLElement>(".agent-row")];
const rowOf = (name: string) => rows().find((one) => one.querySelector(".menu-row-title")?.textContent === name)!;
const titles = () => rows().map((one) => one.querySelector(".menu-row-title")?.textContent);
const under = (name: string) => rowOf(name).querySelector(".menu-row-under")?.textContent;
const keyOf = (name: string) => rowOf(name).querySelector<HTMLButtonElement>(".set-key");
/** The label of the group a row stands in. */
const sectionOf = (name: string) => {
	let label: string | null = null;
	for (const node of container.querySelectorAll(".menu-label, .agent-row")) {
		if (node.classList.contains("menu-label")) label = node.textContent;
		else if (node.querySelector(".menu-row-title")?.textContent === name) return label;
	}
	return null;
};
/** The page closed and opened again. */
async function reopen() {
	await act(async () => root.render(<div />));
	await showList();
}

test("the five first-class agents stand in their fixed order, Ready over Needs setup, the rest behind the door", async () => {
	expect(agents.FIRST_CLASS).toEqual(["hotline", "claude-acp", "codex-acp", "antigravity-acp", "grok-build"]);
	await showList();
	expect(labels()).toEqual(["Ready", "Needs setup"]);
	expect(titles()).toEqual(["Hotline Agent", "Claude Code", "Codex", "Google Antigravity", "Grok Build"]);
	const door = container.querySelector<HTMLButtonElement>("button.menu-row[data-quiet]")!;
	expect(door.querySelector(".menu-row-title")?.textContent).toBe("Other agents");
	expect(door.querySelector(".menu-row-under")?.textContent).toBe("Best effort · 2 ready");
	await act(async () => door.click());
	expect(pressed).toEqual(["others"]);
});

test("the agent in use has the tick and the chevron and opens its own page; a ready row has nothing at its right", async () => {
	await showList();
	const claude = rowOf("Claude Code");
	expect(claude.tagName).toBe("BUTTON");
	expect(claude.hasAttribute("data-in-use")).toBe(true);
	expect(claude.querySelector(".agent-check svg")).not.toBeNull();
	expect(claude.querySelector(".model-page-chevron")).not.toBeNull();
	expect(under("Claude Code")).toBe("Opus 5.5 · High");
	await act(async () => claude.click());
	expect(pressed).toEqual(["agent"]);
	expect(core().asked("session.set_backend")).toEqual([]);
	const codex = rowOf("Codex");
	expect(codex.hasAttribute("data-in-use")).toBe(false);
	expect(codex.querySelector(".agent-check, .model-page-chevron, .set-key")).toBeNull();
	// Only the in-use row has a tick anywhere on the page.
	expect(container.querySelectorAll(".agent-check")).toHaveLength(1);
});

test("a ready row switches on press, to the model its line names", async () => {
	await showList();
	expect(under("Codex")).toBe("GPT-5.5");
	expect(under("Hotline Agent")).toBe("Sonnet 5");
	await act(async () => rowOf("Codex").click());
	await act(async () => rowOf("Hotline Agent").click());
	expect(core().asked("session.set_backend")).toEqual([
		{ personaId: "mack", backendId: "codex-acp", modelId: "gpt-5.5" },
		{ personaId: "mack", backendId: "hotline", modelId: "anthropic/claude-sonnet-5" },
	]);
});

test("an agent that needs something first says what on its row, with the one quiet key that does it", async () => {
	await showList();
	expect(under("Google Antigravity")).toBe("Signed out");
	expect(keyOf("Google Antigravity")?.textContent).toBe("Sign in");
	expect(under("Grok Build")).toBe("Not installed");
	expect(keyOf("Grok Build")?.textContent).toBe("Set up↗");
	// A row that needs setting up is not a switch itself: only its key acts.
	expect(rowOf("Grok Build").tagName).toBe("DIV");
	// Hotline Agent with no account connected sends the person to connect one.
	pressed.length = 0;
	const { AgentsPage } = await import("../src/components/AgentSwitcher");
	await act(async () => {
		root.render(<AgentsPage entry={entry()} models={[]} onSaid={() => {}} onOpenAgent={() => {}} onOthers={() => {}} onProviders={() => pressed.push("providers")} />);
	});
	await settle();
	expect(under("Hotline Agent")).toBe("No account connected");
	await act(async () => keyOf("Hotline Agent")!.click());
	expect(pressed).toEqual(["providers"]);
});

test("pressed, the tick moves to the new agent at once and beats while it starts, with no chevron; a busy teammate's waits for the turn", async () => {
	backendAnswer = { kind: "hold" };
	await showList();
	await act(async () => rowOf("Codex").click());
	const codex = rowOf("Codex");
	expect(codex.hasAttribute("data-in-use")).toBe(true);
	expect(codex.querySelector(".agent-check")?.classList.contains("beat")).toBe(true);
	expect(codex.querySelector(".model-page-chevron")).toBeNull();
	expect(under("Codex")).toBe("Starting");
	expect(codex.querySelector(".menu-row-under")?.getAttribute("data-tone")).toBe("moving");
	// The agent being left is a plain ready row: one tick on the page.
	expect(rowOf("Claude Code").hasAttribute("data-in-use")).toBe(false);
	expect(container.querySelectorAll(".agent-check")).toHaveLength(1);

	await act(async () => root.unmount());
	root = (await import("react-dom/client")).createRoot(container);
	await showList(entry("claude-acp", "thinking"));
	await act(async () => rowOf("Codex").click());
	expect(under("Codex")).toBe("After this turn");
});

test("a switch pressed here that lands opens the new agent's own page; one that is refused stays on the list", async () => {
	await showList();
	await act(async () => rowOf("Codex").click());
	await settle();
	// The desk has answered, and the teammate is not there yet: the list stands.
	expect(pressed).toEqual([]);
	// The roster says it runs on Codex now.
	await act(async () => {
		const { AgentsPage } = await import("../src/components/AgentSwitcher");
		root.render(
			<div className="menu-pane">
				<AgentsPage entry={entry("codex-acp")} models={roomModels} onSaid={() => {}} onOpenAgent={() => pressed.push("agent")} onOthers={() => pressed.push("others")} onProviders={() => pressed.push("providers")} />
			</div>,
		);
	});
	await settle();
	expect(pressed).toEqual(["agent"]);
	// Once only: nothing more on a later render.
	await settle();
	expect(pressed).toEqual(["agent"]);

	// A teammate that came to be on another agent without a press here opens nothing.
	await act(async () => root.unmount());
	root = (await import("react-dom/client")).createRoot(container);
	await showList();
	await showList(entry("codex-acp"));
	expect(pressed).toEqual([]);

	// Refused: the row says why and the page stays.
	await act(async () => root.unmount());
	root = (await import("react-dom/client")).createRoot(container);
	backendAnswer = { kind: "refuse", error: "Codex is not ready: Not installed" };
	await showList();
	await act(async () => rowOf("Codex").click());
	await settle();
	expect(pressed).toEqual([]);
});

test("a refused switch says why on the row it was pressed on, with the key that helps, and the tick never leaves the agent in use", async () => {
	backendAnswer = { kind: "refuse", error: "Codex is not ready: Not installed" };
	await showList();
	await act(async () => rowOf("Codex").click());
	await settle();
	const codex = rowOf("Codex");
	expect(codex.querySelector(".menu-row-under")?.getAttribute("data-tone")).toBe("danger");
	expect(under("Codex")).toBe("No longer installed");
	expect(codex.querySelector<HTMLElement>(".menu-row-under")?.title).toBe("Codex is not ready: Not installed");
	expect(keyOf("Codex")?.textContent).toBe("Set up↗");
	expect(rowOf("Claude Code").hasAttribute("data-in-use")).toBe(true);
	// It stays where it was pressed, under Ready.
	expect(titles().slice(0, 3)).toEqual(["Hotline Agent", "Claude Code", "Codex"]);
});

test("the desk's word on a switch is the row's: on its way, waiting for a turn, or why it did not land with the teammate back where it was", async () => {
	// On its way: the record already names Codex, and the desk says it is starting.
	const moving = entry("codex-acp");
	moving.session = { ...moving.session, agentSwitch: { backendId: "codex-acp" } };
	await showList(moving);
	expect(under("Codex")).toBe("Starting");
	expect(rowOf("Codex").querySelector(".agent-check")?.classList.contains("beat")).toBe(true);
	expect(container.querySelectorAll(".agent-check")).toHaveLength(1);

	moving.session = { ...moving.session, agentSwitch: { backendId: "codex-acp", waiting: true } };
	await showList(moving);
	expect(under("Codex")).toBe("After this turn");

	// It did not start: the desk put the teammate back on Claude Code, and the row says why.
	const back = entry("claude-acp");
	back.session = { ...back.session, agentSwitch: { backendId: "codex-acp", failure: "startup", said: "Agent did not start: codex-acp never answered." } };
	await showList(back);
	expect(rowOf("Claude Code").hasAttribute("data-in-use")).toBe(true);
	expect(rowOf("Claude Code").querySelector(".agent-check:not(.beat)")).not.toBeNull();
	expect(under("Codex")).toBe("Didn't start");
	expect(rowOf("Codex").querySelector<HTMLElement>(".menu-row-under")?.title).toBe("Agent did not start: codex-acp never answered.");
	expect(keyOf("Codex")?.textContent).toBe("Try again");
	await act(async () => keyOf("Codex")!.click());
	expect(core().asked("session.set_backend")).toEqual([{ personaId: "mack", backendId: "codex-acp", modelId: "gpt-5.5" }]);

	// A sign-in that expired says so.
	back.session = { ...back.session, agentSwitch: { backendId: "codex-acp", failure: "agent_auth", said: "Agent sign-in expired: Sign in again." } };
	await showList(back);
	expect(under("Codex")).toBe("Needs sign-in");
});

const wait = (ms: number) => act(async () => { await new Promise((resolve) => setTimeout(resolve, ms)); });
/** The desk's list once an agent is signed in. */
const signedIn = (id: string) => { listed = listed.map((one) => (one.id === id ? { ...one, signIn: false } : one)); };

test("Sign in signs the agent in on its own row: the line says where it got, the teammate stays, and the row moves under Ready at once, a press away", async () => {
	signInPolls = [{ state: "running", output: "", method: "agent" }, { state: "succeeded", output: "" }];
	await showList();
	await act(async () => keyOf("Google Antigravity")!.click());
	await settle();
	expect(core().asked("backend.auth.start")).toEqual([{ backendId: "antigravity-acp", cols: expect.any(Number), rows: 24 }]);
	expect(under("Google Antigravity")).toBe("Finish in your browser");
	expect(keyOf("Google Antigravity")?.textContent).toBe("Cancel");
	signedIn("antigravity-acp");
	await wait(260);
	await settle();
	// Under Ready at once, in the page's own order, with its model, a press
	// away (owner, 2026-12-09): no key, and the teammate stays where it is.
	expect(sectionOf("Google Antigravity")).toBe("Ready");
	expect(titles().indexOf("Google Antigravity")).toBe(agents.FIRST_CLASS.filter((id) => id !== "grok-build").indexOf("antigravity-acp"));
	expect(rowOf("Google Antigravity").tagName).toBe("BUTTON");
	expect(under("Google Antigravity")).toBe("Gemini 3.5 Pro");
	expect(keyOf("Google Antigravity")).toBeNull();
	expect(rowOf("Claude Code").hasAttribute("data-in-use")).toBe(true);
	expect(core().asked("session.set_backend")).toEqual([]);
	// Pressed, the teammate moves there.
	await act(async () => rowOf("Google Antigravity").click());
	await settle();
	expect(core().asked("session.set_backend")).toHaveLength(1);
	// The page opened again: still under Ready.
	await reopen();
	expect(sectionOf("Google Antigravity")).toBe("Ready");
	// Nothing of it reaches the conversation: no prompt, no card.
	expect(core().asked("session.prompt")).toEqual([]);
});

test("a sign-in runs the same when React mounts the page twice, as the dev window does", async () => {
	signInPolls = [{ state: "running", output: "", method: "agent" }];
	const { StrictMode } = await import("react");
	const { AgentsPage } = await import("../src/components/AgentSwitcher");
	await act(async () => {
		root.render(
			<StrictMode>
				<AgentsPage entry={entry()} models={roomModels} onSaid={() => {}} onOpenAgent={() => {}} onOthers={() => {}} onProviders={() => {}} />
			</StrictMode>,
		);
	});
	await settle();
	await act(async () => keyOf("Google Antigravity")!.click());
	await settle();
	// Started, polled, and never cancelled: the line says where it got.
	expect(core().asked("backend.auth.start")).toHaveLength(1);
	expect(core().asked("backend.auth.cancel")).toEqual([]);
	expect(under("Google Antigravity")).toBe("Finish in your browser");
});

test("Cancel ends a sign-in under way, leaving the page ends it too, and one that fails says so with Try again", async () => {
	await showList();
	await act(async () => keyOf("Google Antigravity")!.click());
	await settle();
	expect(under("Google Antigravity")).toBe("Signing in");
	await act(async () => keyOf("Google Antigravity")!.click());
	expect(core().asked("backend.auth.cancel")).toEqual([{ backendId: "antigravity-acp", id: "attempt-1" }]);
	expect(under("Google Antigravity")).toBe("Signed out");
	expect(keyOf("Google Antigravity")?.textContent).toBe("Sign in");

	await act(async () => keyOf("Google Antigravity")!.click());
	await settle();
	await act(async () => root.unmount());
	expect(core().asked("backend.auth.cancel")).toHaveLength(2);
	root = (await import("react-dom/client")).createRoot(container);

	signInPolls = [{ state: "failed", output: "", error: "Sign-in timed out. You can try again." }];
	await showList();
	await act(async () => keyOf("Google Antigravity")!.click());
	await settle();
	await settle();
	expect(under("Google Antigravity")).toBe("Sign-in didn't finish");
	expect(rowOf("Google Antigravity").querySelector<HTMLElement>(".menu-row-under")?.title).toBe("Sign-in timed out. You can try again.");
	expect(rowOf("Google Antigravity").querySelector(".menu-row-under")?.getAttribute("data-tone")).toBe("danger");
	expect(keyOf("Google Antigravity")?.textContent).toBe("Try again");
});

test("a terminal login opens in a sheet over the window, titled with the agent; the row is as it was, and closing the sheet is Cancel", async () => {
	signInPolls = [{ state: "running", output: "Paste code here if prompted > ", method: "terminal" }];
	await showList();
	const before = titles();
	await act(async () => keyOf("Google Antigravity")!.click());
	await settle();
	await settle();
	const sheet = document.querySelector<HTMLElement>('[role="dialog"][aria-modal="true"]')!;
	expect(sheet.getAttribute("aria-label")).toBe("Sign in to Google Antigravity");
	expect(sheet.querySelector(".signin-sheet-title")?.textContent).toBe("Sign in to Google Antigravity");
	// Over the window, not in the pane: the list keeps its rows and its places.
	expect(container.contains(sheet)).toBe(false);
	expect(titles()).toEqual(before);
	expect(under("Google Antigravity")).toBe("Finish in the terminal");
	expect(keyOf("Google Antigravity")?.textContent).toBe("Cancel");
	expect(rowOf("Google Antigravity").nextElementSibling).toBe(rowOf("Grok Build"));
	await act(async () => sheet.querySelector<HTMLButtonElement>('button[aria-label="Close"]')!.click());
	expect(core().asked("backend.auth.cancel")).toEqual([{ backendId: "antigravity-acp", id: "attempt-1" }]);
	expect(document.querySelector('[role="dialog"]')).toBeNull();
	expect(under("Google Antigravity")).toBe("Signed out");
});

test("the sheet's terminal is as many columns as fit, up to 80 and down to 40, so nothing scrolls sideways", () => {
	// A 1280 window: the sheet's 640, 580 inside, 80 cells of 7.2 less one spare.
	expect(agents.signInTerminal(1280, 7.2)).toEqual({ cols: 79, rows: 24 });
	// The narrowest window, 520: the sheet takes it less 16 a side, and the terminal what fits.
	expect(agents.signInTerminal(520, 7.2)).toEqual({ cols: 58, rows: 24 });
	expect(58 * 7.2).toBeLessThanOrEqual(520 - 32 - 40 - 20);
	expect(agents.signInTerminal(200, 7.2).cols).toBe(40);
	expect(agents.signInTerminal(4000, 6).cols).toBe(80);
});

test("a switch that did not land for want of a sign-in is signed in on its row, then Ready, the tick still on the agent the teammate went back to", async () => {
	signInPolls = [{ state: "succeeded", output: "" }];
	const back = entry("claude-acp");
	back.session = { ...back.session, agentSwitch: { backendId: "codex-acp", failure: "agent_auth", said: "Agent sign-in expired: Sign in again." } };
	await showList(back);
	expect(under("Codex")).toBe("Needs sign-in");
	expect(keyOf("Codex")?.textContent).toBe("Sign in");
	await act(async () => keyOf("Codex")!.click());
	await settle();
	await settle();
	expect(core().asked("backend.auth.start")).toEqual([{ backendId: "codex-acp", cols: expect.any(Number), rows: 24 }]);
	expect(rowOf("Codex").tagName).toBe("BUTTON");
	expect(keyOf("Codex")).toBeNull();
	expect(sectionOf("Codex")).toBe("Ready");
	expect(rowOf("Claude Code").hasAttribute("data-in-use")).toBe(true);
	expect(core().asked("session.set_backend")).toEqual([]);
});

test("behind the door: less tested, ready ones one line each, a sign-in under Needs setup, and the not installed folded with their count", async () => {
	await showOthers();
	expect(container.querySelector(".agent-door-hint")?.textContent).toBe("Less tested, may break");
	expect(labels()).toEqual(["Ready", "Needs setup"]);
	expect(titles()).toEqual(["Kimi CLI", "OpenCode", "Gemini CLI"]);
	expect(rowOf("Kimi CLI").querySelector(".menu-row-under")).toBeNull();
	expect(rowOf("Kimi CLI").hasAttribute("data-plain")).toBe(true);
	expect(keyOf("Gemini CLI")?.textContent).toBe("Sign in");
	const fold = container.querySelector<HTMLButtonElement>(".agent-fold")!;
	expect(fold.textContent).toBe("Not installed2");
	expect(fold.getAttribute("aria-expanded")).toBe("false");
	await act(async () => fold.click());
	expect(titles()).toEqual(["Kimi CLI", "OpenCode", "Gemini CLI", "Amp", "Corust Agent"]);
	// One line each under the fold, which already says why; the reason is the tooltip.
	expect(rowOf("Amp").querySelector(".menu-row-under")).toBeNull();
	expect(rowOf("Corust Agent").querySelector(".menu-row-under")).toBeNull();
	expect(rowOf("Corust Agent").querySelector<HTMLElement>(".menu-row-words")?.title).toBe("Desk can't see it");
	expect(keyOf("Amp")?.textContent).toBe("Set up↗");
});

test("a teammate on an agent behind the door: the door names it, and its row there has the tick", async () => {
	await showList(entry("kimi"));
	expect(container.querySelector("button.menu-row[data-quiet] .menu-row-under")?.textContent).toBe("In use · Kimi CLI");
	expect(container.querySelectorAll(".agent-row[data-in-use]")).toHaveLength(0);
	await showOthers(entry("kimi"));
	expect(rowOf("Kimi CLI").hasAttribute("data-in-use")).toBe(true);
});

test("an agent never looked at here says Checking where it stands, offers no press, and settles to what its look found", async () => {
	// Installed, never looked at on this desk: signed in or not is not known.
	listed = desk().map((one) => (one.id === "codex-acp" ? backend("codex-acp", "Codex", { checking: true }) : one));
	await showList();
	expect(titles()).toEqual(["Hotline Agent", "Claude Code", "Codex", "Google Antigravity", "Grok Build"]);
	expect(under("Codex")).toBe("Checking");
	expect(rowOf("Codex").tagName).toBe("DIV");
	expect(keyOf("Codex")).toBeNull();
	// Its name a step dimmer than its pressable peers (index.css).
	expect(rowOf("Codex").hasAttribute("data-checking")).toBe(true);
	expect(rowOf("Codex").getAttribute("aria-disabled")).toBe("true");
	// Its look lands signed out: the list is read again and the row says so
	// where it stands, under the pointer, with no regrouping.
	listed = desk().map((one) => (one.id === "codex-acp" ? backend("codex-acp", "Codex", { signIn: true }) : one));
	await act(async () => { await new Promise((resolve) => setTimeout(resolve, 2_100)); });
	await settle();
	expect(under("Codex")).toBe("Signed out");
	expect(keyOf("Codex")?.textContent).toBe("Sign in");
	expect(sectionOf("Codex")).toBe("Ready");
	// Settled, the list is not read again.
	const reads = core().asked("backends.list").length;
	await act(async () => { await new Promise((resolve) => setTimeout(resolve, 2_100)); });
	expect(core().asked("backends.list").length).toBe(reads);
	// Opened again, it stands with the others that need setting up.
	await reopen();
	expect(sectionOf("Codex")).toBe("Needs setup");
}, 10_000);

test("a row still checking is a step dimmer than its pressable peers", async () => {
	const css = await Bun.file(new URL("../src/index.css", import.meta.url)).text();
	expect(css).toMatch(/\.agent-row\[data-checking\] \.menu-row-title \{\s*color: color-mix\(in oklab, var\(--ink-3\) 55%, var\(--ink-4\)\);/);
});

test("signed in with an API key, the row says so, since the key is billed", async () => {
	signInPolls = [{ state: "running", output: "", method: "api-key" }, { state: "succeeded", output: "", method: "api-key" }];
	await showList();
	await act(async () => keyOf("Google Antigravity")!.click());
	await wait(260);
	await settle();
	expect(under("Google Antigravity")).toBe("Signed in with API key");
	expect(sectionOf("Google Antigravity")).toBe("Ready");
	expect(agents.failureWords({ kind: "agent_auth" }).words.split(" ").length).toBeLessThanOrEqual(5);
});

test("Grok Build is one row: a teammate stored on its old id, cursor, is on it, and cursor is never a row of its own", async () => {
	listed = [...desk().map((one) => (one.id === "grok-build" ? backend("grok-build", "Grok Build") : one)), backend("cursor", "Cursor")];
	await showList(entry("cursor"));
	expect(titles()).toEqual(["Hotline Agent", "Claude Code", "Codex", "Grok Build", "Google Antigravity"]);
	expect(rowOf("Grok Build").hasAttribute("data-in-use")).toBe(true);
	expect(container.querySelector("button.menu-row[data-quiet] .menu-row-under")?.textContent).toBe("Best effort · 2 ready");
	await showOthers(entry("cursor"));
	expect(titles()).not.toContain("Cursor");
	expect(agents.canonicalAgent("cursor")).toBe("grok-build");
});

/** The desk's list with Antigravity not installed, Hotline's own copy not set up yet. */
const agyMissing = () => desk().map((one) => (one.id === "antigravity-acp" ? backend("antigravity-acp", "Google Antigravity", { unavailable: "Not installed", models: one.models ?? [] }) : one));

test("Set up on Antigravity sets its program up at the desk: Setting up, then a tick and Installed where it stands, under Ready once the page opens again", async () => {
	listed = agyMissing();
	await showList();
	setUpPolls = [{ state: "installing" }, { state: "installing" }, { state: "installed" }];
	expect(sectionOf("Google Antigravity")).toBe("Needs setup");
	expect(under("Google Antigravity")).toBe("Not installed");
	// Done at the desk, not in the browser: no arrow out.
	expect(keyOf("Google Antigravity")?.textContent).toBe("Set up");
	await act(async () => keyOf("Google Antigravity")!.click());
	await settle();
	expect(core().asked("harness.setup")).toEqual([{ backendId: "antigravity-acp" }]);
	expect(under("Google Antigravity")).toBe("Setting up");
	expect(keyOf("Google Antigravity")).toBeNull();
	const before = titles();
	listed = desk();
	signedIn("antigravity-acp");
	await wait(1700);
	await settle();
	expect(titles()).toEqual(before);
	expect(sectionOf("Google Antigravity")).toBe("Needs setup");
	// Its line says what it is now, not the key's own words again.
	expect(under("Google Antigravity")).toBe("Installed");
	expect(rowOf("Google Antigravity").querySelector(".agent-signed svg")).not.toBeNull();
	expect(core().asked("session.set_backend")).toEqual([]);
	await reopen();
	expect(sectionOf("Google Antigravity")).toBe("Ready");
});

test("a set-up the desk refuses says why in its words; one that fails offers Try again; other agents' Set up still opens the docs", async () => {
	listed = agyMissing();
	setUpAnswer = { refuse: "Set up at the desk" };
	await showList();
	await act(async () => keyOf("Google Antigravity")!.click());
	await settle();
	// Where it is done, said calmly as "Not installed" is: no cross, no danger tone, no key.
	expect(under("Google Antigravity")).toBe("Set up at the desk");
	expect(rowOf("Google Antigravity").querySelector(".menu-row-under")?.hasAttribute("data-tone")).toBe(false);
	expect(rowOf("Google Antigravity").querySelector(".menu-row-under svg")).toBeNull();
	expect(keyOf("Google Antigravity")).toBeNull();

	await act(async () => root.render(<div />));
	setUpAnswer = { state: "failed", error: "Download failed" };
	await showList();
	await act(async () => keyOf("Google Antigravity")!.click());
	await settle();
	expect(under("Google Antigravity")).toBe("Download failed");
	expect(keyOf("Google Antigravity")?.textContent).toBe("Try again");
	// Grok Build, not installed, is set up from its docs as before.
	expect(keyOf("Grok Build")?.textContent).toBe("Set up↗");
	expect(core().asked("harness.setup")).toHaveLength(2);
});

test("a sign-in the desk says is done at the desk is said calmly on its row, with no key", async () => {
	signInRefusal = "Sign in at the desk.";
	await showList();
	await act(async () => keyOf("Google Antigravity")!.click());
	await settle();
	expect(under("Google Antigravity")).toBe("Sign in at the desk");
	expect(rowOf("Google Antigravity").querySelector(".menu-row-under")?.hasAttribute("data-tone")).toBe(false);
	expect(rowOf("Google Antigravity").querySelector(".menu-row-under svg")).toBeNull();
	expect(keyOf("Google Antigravity")).toBeNull();
	expect(agents.atTheDesk("Set up at the desk")).toBe("Set up at the desk");
	expect(agents.atTheDesk("Download failed")).toBeNull();
});

test("the sheet's key names where the link goes, and a long host is cut short of the note", async () => {
	expect(agents.linkHost("https://auth.openai.com/oauth/authorize?client_id=x")).toBe("auth.openai.com");
	expect(agents.linkHost("not a link")).toBe("link");
	const long = `${"sign-in-".repeat(8)}accounts.example-identity-provider.com`;
	expect(agents.linkHost(`https://${long}/authorize`)).toBe(long);
	// The words are in a span the key may cut with an ellipsis; the note keeps its width.
	const css = await Bun.file(new URL("../src/index.css", import.meta.url)).text();
	const rule = (selector: string) => css.slice(css.indexOf(`${selector} {`), css.indexOf("}", css.indexOf(`${selector} {`)));
	expect(rule(".signin-sheet-note")).toContain("flex: none");
	expect(rule(".signin-sheet-open")).toContain("min-width: 0");
	expect(rule(".signin-sheet-open")).toContain("flex-shrink: 1");
	expect(rule(".signin-sheet-open > span")).toContain("text-overflow: ellipsis");
	expect(rule(".signin-sheet-open > span")).toContain("overflow: hidden");
	const source = await Bun.file(new URL("../src/components/AgentSwitcher.tsx", import.meta.url)).text();
	expect(source).toContain('className="set-key signin-sheet-open" title={link}');
});

test("the sheet offers a sign-in address only when it is whole", () => {
	const row = (text: string, wrapped = false) => ({ text, wrapped });
	const url = "https://claude.ai/oauth/authorize?code=true&client_id=9d1c250a&state=Zx81";
	// Printed on one line and wrapped by the terminal: joined, whole.
	expect(agents.wholeLink([row("Open this to sign in:"), row(url.slice(0, 40)), row(url.slice(40), true), row(""), row("Paste code here >")], 40)).toBe(url);
	// Short of the edge, followed by words: whole.
	expect(agents.wholeLink([row(`Visit ${url} to sign in.`)], 200)).toBe(url);
	// Broken by the agent itself at the right edge: perhaps cut, not offered.
	expect(agents.wholeLink([row(url.slice(0, 40)), row(url.slice(40))], 40)).toBeNull();
	// Broken short of the edge, the next row carrying on: not offered either.
	expect(agents.wholeLink([row(`  ${url.slice(0, 30)}`), row(`  ${url.slice(30)}`)], 80)).toBeNull();
	// Not https: never.
	expect(agents.wholeLink([row("http://example.com/login now")], 80)).toBeNull();
	// An OSC 8 link names its address whole.
	expect(agents.osc8Link(`id=1;${url}`)).toBe(url);
	expect(agents.osc8Link(";")).toBeNull();
	expect(agents.osc8Link(";file:///etc/passwd")).toBeNull();
});

test("rows keep the places the page opened with, in the page's order", () => {
	const placed = new Map<string, "ready" | "setup">();
	const rank = (id: string) => ["a", "b", "c"].indexOf(id);
	expect(agents.keepPlaces({ ready: [{ id: "a" }], setup: [{ id: "b" }, { id: "c" }] }, placed, rank)).toEqual({ ready: [{ id: "a" }], setup: [{ id: "b" }, { id: "c" }] });
	// b lands ready, a drops to setup: neither moves until the page opens again.
	expect(agents.keepPlaces({ ready: [{ id: "b" }], setup: [{ id: "a" }, { id: "c" }] }, placed, rank)).toEqual({ ready: [{ id: "a" }], setup: [{ id: "b" }, { id: "c" }] });
});

test("a row still checking is not counted as ready behind the door", () => {
	const others = agents.agentPage([{ id: "kimi", name: "Kimi CLI", models: [], checking: true }, { id: "opencode", name: "OpenCode", models: [] }], "claude-acp", null).others;
	expect(agents.doorWords(others)).toBe("Best effort · 1 ready");
});

test("every reason a row gives is a few words, from the core's failure kinds and the switch's refusals", () => {
	for (const kind of ["not_ready", "no_agent", "startup", "agent_auth", "no_provider", "account_gone", "harness_outdated", "not_back", "something_new"]) {
		const { words } = agents.failureWords({ kind });
		expect(words.split(" ").length).toBeLessThanOrEqual(5);
	}
	expect(agents.failureWords({ kind: "startup" })).toEqual({ words: "Didn't start", key: "try-again" });
	// True of a first sign-in and an expired one alike.
	expect(agents.failureWords({ kind: "agent_auth" })).toEqual({ words: "Needs sign-in", key: "sign-in" });
	expect(agents.failureWords({ kind: "not_ready" })).toEqual({ words: "No longer installed", key: "set-up" });
	// The record could not be put back: the row does not claim it went back.
	expect(agents.failureWords({ kind: "not_back" })).toEqual({ words: "Didn't start, still on it", key: null });
});

test("the in-use line gives way whole parts at a time: Fast, then the context size, and only then the model's name is cut", () => {
	expect(agents.splitContext("Claude Opus 5.5 (1M)")).toEqual({ model: "Claude Opus 5.5", context: "1M" });
	expect(agents.splitContext("Opus 5.5 (1M context)")).toEqual({ model: "Opus 5.5", context: "1M" });
	expect(agents.splitContext("sonnet[1m]")).toEqual({ model: "sonnet", context: "1M" });
	expect(agents.splitContext("GPT-5.5 (Codex)")).toEqual({ model: "GPT-5.5 (Codex)", context: null });
	const parts = agents.lineParts({ model: "Claude Opus 5.5 (1M)", context: null, effort: "Xhigh", fast: "Fast" });
	expect(agents.shedSteps(parts)).toEqual(["Claude Opus 5.5 (1M) · Xhigh · Fast", "Claude Opus 5.5 (1M) · Xhigh", "Claude Opus 5.5 · Xhigh"]);
	expect(agents.shedSteps(agents.lineParts({ model: "Opus 5.5", context: null, effort: "High", fast: null }))).toEqual(["Opus 5.5 · High"]);
});

test("FitLine drops parts until the line fits its width, and says the whole line on hover", async () => {
	const { FitLine } = await import("../src/components/AgentSwitcher");
	// Seven pixels a character, in a line as wide as the test says.
	let width = 200;
	const proto = window.HTMLElement.prototype;
	const was = { scroll: Object.getOwnPropertyDescriptor(proto, "scrollWidth"), client: Object.getOwnPropertyDescriptor(proto, "clientWidth") };
	Object.defineProperty(proto, "scrollWidth", { configurable: true, get(this: HTMLElement) { return (this.textContent?.length ?? 0) * 7; } });
	Object.defineProperty(proto, "clientWidth", { configurable: true, get() { return width; } });
	try {
		const parts = agents.lineParts({ model: "Claude Opus 5.5 (1M)", context: null, effort: "Xhigh", fast: "Fast" });
		const line = () => container.querySelector<HTMLElement>(".menu-row-under")!;
		// Fast alone goes where that is enough.
		await act(async () => root.render(<FitLine key="wide" parts={parts} />));
		expect(line().textContent).toBe("Claude Opus 5.5 (1M) · Xhigh");
		expect(line().title).toBe("Claude Opus 5.5 (1M) · Xhigh · Fast");
		// Narrower, the context size goes too; what is left is cut by its ellipsis.
		width = 120;
		await act(async () => root.render(<FitLine key="narrow" parts={parts} />));
		expect(line().textContent).toBe("Claude Opus 5.5 · Xhigh");
	} finally {
		if (was.scroll !== undefined) Object.defineProperty(proto, "scrollWidth", was.scroll);
		else delete (proto as unknown as Record<string, unknown>)["scrollWidth"];
		if (was.client !== undefined) Object.defineProperty(proto, "clientWidth", was.client);
		else delete (proto as unknown as Record<string, unknown>)["clientWidth"];
	}
});
