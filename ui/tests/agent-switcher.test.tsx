import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { BackendChoice, ConfigChoice } from "../src/generated/contract";
import type { RosterEntry } from "../src/wire";
import { installDom } from "./dom";

// The menu's one Agent page (owner's pick, 2026-12-09): a strip of the
// first-class agents' marks in their fixed order and a last one for the
// rest, over the agent looked at. It opens on the agent in use; looking at
// another changes nothing; a ready one lists its models and one picked moves
// the teammate there; one that needs something says so with its one key.

Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }) } });
const { replaceDesks, setActiveDesk, wireFor } = await import("../src/desks");
const agents = await import("../src/agents");
const native = await import("../src/native");

/** The desk's agents, as `backends.list` answers. */
let listed: BackendChoice[] = [];
/** How `session.set_backend` answers: at once, held until released, or refused. */
let backendAnswer: { kind: "ok" } | { kind: "hold" } | { kind: "refuse"; error: string } = { kind: "ok" };
/** What `backend.auth.poll` answers, in turn; the last again once they run out. */
let signInPolls: { state: "running" | "succeeded" | "failed"; output: string; error?: string; method?: "agent" | "terminal" | "api-key" }[] = [];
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
/** A desk as the mock draws it: Claude Code in use, Codex and Muse Code ready, Antigravity signed out, Grok Build not installed, more behind the door. */
const desk = (): BackendChoice[] => [
	backend("hotline", "Hotline Agent"),
	backend("muse-acp", "Muse Code", { models: [{ id: "muse-wonder-1.0", name: "muse-wonder-1.0" }] }),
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
async function showPage(row: RosterEntry = entry(), models: ConfigChoice[] = roomModels, strict = false) {
	pressed.length = 0;
	const { MenuPageView } = await import("../src/components/MenuPages");
	const { StrictMode } = await import("react");
	const page = (
		<div className="menu-pane">
			<MenuPageView
				page={{ kind: "model" }}
				entry={row}
				roster={[row]}
				jobs={[]}
				models={models}
				onPage={(next) => pressed.push(`page:${next.kind}`)}
				onBack={() => pressed.push("back")}
				onSaid={(said) => said !== null && pressed.push(`said:${said}`)}
				onProviders={() => pressed.push("providers")}
				onOpenThread={() => {}}
				onOpenTeammateThread={() => {}}
				onFollowUp={() => {}}
				onGoToCard={() => {}}
				onAskLoop={() => {}}
				onDeleted={() => {}}
			/>
		</div>
	);
	await act(async () => {
		root.render(strict ? <StrictMode>{page}</StrictMode> : page);
	});
	await settle();
}
const settle = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });
const wait = (ms: number) => act(async () => { await new Promise((resolve) => setTimeout(resolve, ms)); });
/** What is in sight: not inside anything hidden. */
const seen = <E extends Element>(list: Iterable<E>) => [...list].filter((one) => one.closest("[hidden]") === null);
const tabs = () => [...container.querySelectorAll<HTMLButtonElement>('.agent-strip [role="tab"]')];
const tab = (name: string) => tabs().find((one) => one.title === name)!;
const look = (name: string) => act(async () => tab(name).click());
const selected = () => tabs().find((one) => one.getAttribute("aria-selected") === "true")?.title;
const dotOn = () => tabs().filter((one) => one.querySelector(".agent-tab-dot") !== null).map((one) => one.title);
const dimmed = () => tabs().filter((one) => one.hasAttribute("data-dim")).map((one) => one.title);
const name = () => container.querySelector(".agent-name")?.textContent;
const stateLine = () => seen(container.querySelectorAll<HTMLElement>(".model-page-fixed .state-line"))[0];
const line = () => stateLine()?.textContent;
const key = () => seen(container.querySelectorAll<HTMLButtonElement>(".agent-need-key .agent-key"))[0];
const models = () => seen(container.querySelectorAll<HTMLButtonElement>('.menu-scroll .model-page-row[role="radio"]'));
const modelNames = () => models().map((one) => one.querySelector(".model-page-name")?.textContent);
const model = (title: string) => models().find((one) => one.querySelector(".model-page-name")?.textContent === title)!;
const slider = () => container.querySelector('input[type="range"][aria-label="Effort"]');
const labels = () => seen(container.querySelectorAll(".menu-label")).map((one) => one.textContent);
const rows = () => seen(container.querySelectorAll<HTMLElement>(".agent-others .agent-row"));
const rowOf = (title: string) => rows().find((one) => one.querySelector(".menu-row-title")?.textContent === title)!;
const titles = () => rows().map((one) => one.querySelector(".menu-row-title")?.textContent);
const keyOf = (title: string) => rowOf(title).querySelector<HTMLButtonElement>(".set-key");
/** The page closed and opened again. */
async function reopen(row: RosterEntry = entry()) {
	await act(async () => root.render(<div />));
	await showPage(row);
}
/** The desk's list once an agent is signed in. */
const signedIn = (id: string) => { listed = listed.map((one) => (one.id === id ? { ...one, signIn: false } : one)); };

test("the strip: a mark per first-class agent in its fixed order, then one for the rest; the agent in use looked at and dotted, the ones not ready dimmed", async () => {
	expect(agents.FIRST_CLASS).toEqual(["hotline", "claude-acp", "codex-acp", "antigravity-acp", "grok-build", "muse-acp"]);
	await showPage();
	expect(container.querySelector('.agent-strip[role="tablist"]')).not.toBeNull();
	expect(tabs().map((one) => one.title)).toEqual(["Hotline Agent", "Claude Code", "Codex", "Google Antigravity", "Grok Build", "Muse Code", "Other agents"]);
	// Seven marks fit the pane at its narrowest: each a little smaller, all alike, never wrapped or scrolled.
	expect(container.querySelector<HTMLElement>(".agent-strip")?.style.getPropertyValue("--tabs")).toBe("7");
	const css = await Bun.file(new URL("../src/index.css", import.meta.url)).text();
	expect(css).toMatch(/\.agent-tab \{\s*--tab: min\(40px, \(100cqi - \(var\(--tabs, 7\) - 1\) \* 6px\) \/ var\(--tabs, 7\)\);[^}]*width: var\(--tab\);\s*height: var\(--tab\);\s*flex: none;/);
	expect(selected()).toBe("Claude Code");
	expect(dotOn()).toEqual(["Claude Code"]);
	expect(tab("Claude Code").getAttribute("aria-label")).toBe("Claude Code, in use");
	// Signed out and not installed: dimmed until looked at.
	expect(dimmed()).toEqual(["Google Antigravity", "Grok Build"]);
	await look("Grok Build");
	expect(dimmed()).toEqual(["Google Antigravity"]);
	// One tab in the keys' path, the one looked at; the arrows move along the strip.
	expect(tabs().map((one) => one.tabIndex)).toEqual([-1, -1, -1, -1, 0, -1, -1]);
	await act(async () => tab("Grok Build").dispatchEvent(new window.KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true })));
	expect(selected()).toBe("Muse Code");
	await act(async () => tab("Muse Code").dispatchEvent(new window.KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true })));
	expect(selected()).toBe("Other agents");
	expect(document.activeElement).toBe(tab("Other agents"));
	await act(async () => tab("Other agents").dispatchEvent(new window.KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true })));
	expect(selected()).toBe("Hotline Agent");
});

test("it opens on the agent in use: its name, In use, the effort and its models with the tick; Back is the menu", async () => {
	await showPage();
	const back = container.querySelector<HTMLButtonElement>(".band .menu-back")!;
	expect(back.textContent).toBe("Agent");
	expect(back.getAttribute("aria-label")).toBe("Back to the menu");
	expect(name()).toBe("Claude Code");
	expect(line()).toBe("In use");
	expect(slider()).not.toBeNull();
	expect(modelNames()).toEqual(["Opus 5.5"]);
	expect(model("Opus 5.5").getAttribute("aria-checked")).toBe("true");
	expect(container.querySelector(".model-change")).toBeNull();
	await act(async () => back.click());
	expect(pressed).toEqual(["back"]);
});

test("looking at another agent changes nothing: a ready one lists its models, none ticked, with no effort", async () => {
	await showPage();
	await look("Codex");
	expect(selected()).toBe("Codex");
	expect(name()).toBe("Codex");
	expect(line()).toBe("Ready · Pick a model to switch");
	expect(modelNames()).toEqual(["GPT-5.5", "GPT-5.5 Mini"]);
	expect(models().map((one) => one.getAttribute("aria-checked"))).toEqual(["false", "false"]);
	expect(slider()).toBeNull();
	expect(container.querySelector(".model-fast, .agent-permissions")).toBeNull();
	// The teammate stays where it is, and the dot with it.
	expect(dotOn()).toEqual(["Claude Code"]);
	await look("Hotline Agent");
	await look("Other agents");
	await look("Claude Code");
	expect(core().asked("session.set_backend")).toEqual([]);
	expect(pressed).toEqual([]);
});

test("a model picked on a ready agent moves the teammate there on it in one press", async () => {
	await showPage();
	await look("Codex");
	await act(async () => model("GPT-5.5 Mini").click());
	expect(core().asked("session.set_backend")).toEqual([{ personaId: "mack", backendId: "codex-acp", modelId: "gpt-5.5-mini" }]);
	// Hotline Agent's are the room's models, a way to add an account under them.
	await showPage();
	await look("Hotline Agent");
	expect(line()).toBe("Ready · Pick a model to switch");
	expect(modelNames()).toEqual(["Sonnet 5"]);
	expect(container.querySelector(".model-add")?.textContent).toBe("Add an account");
	await act(async () => model("Sonnet 5").click());
	expect(core().asked("session.set_backend").at(-1)).toEqual({ personaId: "mack", backendId: "hotline", modelId: "anthropic/claude-sonnet-5" });
});

test("a harness that lists no models offers its own, which switches with no model named", async () => {
	listed = desk().map((one) => (one.id === "codex-acp" ? backend("codex-acp", "Codex") : one));
	await showPage();
	await look("Codex");
	expect(modelNames()).toEqual(["Its own model"]);
	await act(async () => model("Its own model").click());
	expect(core().asked("session.set_backend")).toEqual([{ personaId: "mack", backendId: "codex-acp" }]);
});

test("picked, the model's tick beats while it starts and the dot moves there at once, a busy teammate's too, with nothing to confirm", async () => {
	backendAnswer = { kind: "hold" };
	await showPage();
	await look("Codex");
	await act(async () => model("GPT-5.5").click());
	expect(line()).toBe("Starting");
	expect(stateLine()?.getAttribute("data-tone")).toBe("moving");
	expect(model("GPT-5.5").getAttribute("aria-checked")).toBe("true");
	expect(model("GPT-5.5").getAttribute("aria-busy")).toBe("true");
	expect(model("GPT-5.5").querySelector(".model-page-check.beat svg")).not.toBeNull();
	expect(model("GPT-5.5 Mini").querySelector(".beat")).toBeNull();
	expect(dotOn()).toEqual(["Codex"]);
	// Pressed again, nothing more is sent.
	await act(async () => model("GPT-5.5").click());
	expect(core().asked("session.set_backend")).toHaveLength(1);
	// Looking elsewhere meanwhile breaks nothing: the agent being left lists its models, and the switch still beats on return.
	await look("Claude Code");
	expect(line()).toBe("Ready · Pick a model to switch");
	await look("Codex");
	expect(model("GPT-5.5").querySelector(".beat")).not.toBeNull();

	await act(async () => root.unmount());
	root = (await import("react-dom/client")).createRoot(container);
	await showPage(entry("claude-acp", "thinking"));
	await look("Codex");
	await act(async () => model("GPT-5.5").click());
	// The desk stops the run and says so in the chat; the page only says it is starting.
	expect(line()).toBe("Starting");
	expect(core().asked("session.set_backend").at(-1)).toEqual({ personaId: "mack", backendId: "codex-acp", modelId: "gpt-5.5" });
	expect(document.querySelector("[role=dialog], [role=alertdialog]")).toBeNull();
});

test("a switch that lands leaves the page where it is: the agent looked at is now the one in use", async () => {
	await showPage();
	await look("Codex");
	await act(async () => model("GPT-5.5").click());
	await settle();
	// The roster says it runs on Codex now.
	const landed = entry("codex-acp");
	landed.session = { ...landed.session, models: [{ id: "gpt-5.5", name: "GPT-5.5" }, { id: "gpt-5.5-mini", name: "GPT-5.5 Mini" }], currentModelId: "gpt-5.5" };
	await showPage(landed);
	expect(selected()).toBe("Codex");
	expect(dotOn()).toEqual(["Codex"]);
	expect(name()).toBe("Codex");
	expect(line()).toBe("In use");
	expect(model("GPT-5.5").getAttribute("aria-checked")).toBe("true");
	expect(model("GPT-5.5").querySelector(".beat")).toBeNull();
	// No page opened, none closed.
	expect(pressed).toEqual([]);
});

test("until a mark is pressed the page looks at the agent in use, wherever it moves", async () => {
	await showPage();
	await showPage(entry("codex-acp"));
	expect(selected()).toBe("Codex");
	expect(line()).toBe("In use");
	// Once one is pressed, it stays looked at.
	await look("Claude Code");
	await showPage(entry("hotline"));
	expect(selected()).toBe("Claude Code");
	expect(line()).toBe("Ready · Pick a model to switch");
	expect(dotOn()).toEqual(["Hotline Agent"]);
});

test("an agent that needs something says what, with the one key that does it on its own under the line, and no models", async () => {
	await showPage();
	await look("Google Antigravity");
	expect(name()).toBe("Google Antigravity");
	expect(line()).toBe("Signed out");
	expect(key()?.textContent).toBe("Sign in");
	expect(models()).toEqual([]);
	await look("Grok Build");
	expect(line()).toBe("Not installed");
	expect(key()?.textContent).toBe("Set up↗");
	expect(models()).toEqual([]);
	// Hotline Agent with no account connected sends the person to connect one.
	await showPage(entry(), []);
	await look("Hotline Agent");
	expect(line()).toBe("No account connected");
	expect(dimmed()).toEqual(["Google Antigravity", "Grok Build"]);
	await act(async () => key()!.click());
	expect(pressed).toEqual(["providers"]);
});

test("a refused switch says why in the state line, with the key that helps, and the dot never leaves the agent in use", async () => {
	backendAnswer = { kind: "refuse", error: "Codex is not ready: Not installed" };
	await showPage();
	await look("Codex");
	await act(async () => model("GPT-5.5").click());
	await settle();
	expect(stateLine()?.getAttribute("data-tone")).toBe("danger");
	expect(line()).toBe("No longer installed");
	expect(stateLine()?.title).toBe("Codex is not ready: Not installed");
	expect(key()?.textContent).toBe("Set up↗");
	expect(dotOn()).toEqual(["Claude Code"]);
	expect(dimmed()).toEqual(["Google Antigravity", "Grok Build"]);
	expect(selected()).toBe("Codex");
});

test("the desk's word on a switch is the page's: on its way, or why it did not land with the teammate back where it was", async () => {
	// On its way: the record already names Codex, and the desk says it is starting.
	const moving = entry("codex-acp");
	moving.session = { ...moving.session, agentSwitch: { backendId: "codex-acp" } };
	await showPage(moving);
	expect(selected()).toBe("Codex");
	expect(dotOn()).toEqual(["Codex"]);
	expect(line()).toBe("Starting");

	// It did not start: the desk put the teammate back on Claude Code, and Codex says why.
	const back = entry("claude-acp");
	back.session = { ...back.session, agentSwitch: { backendId: "codex-acp", failure: "startup", said: "Agent did not start: codex-acp never answered." } };
	await reopen(back);
	expect(dotOn()).toEqual(["Claude Code"]);
	expect(line()).toBe("In use");
	await look("Codex");
	expect(line()).toBe("Didn't start");
	expect(stateLine()?.title).toBe("Agent did not start: codex-acp never answered.");
	expect(key()?.textContent).toBe("Try again");
	await act(async () => key()!.click());
	expect(core().asked("session.set_backend")).toEqual([{ personaId: "mack", backendId: "codex-acp", modelId: "gpt-5.5" }]);

	// A sign-in that expired says so.
	back.session = { ...back.session, agentSwitch: { backendId: "codex-acp", failure: "agent_auth", said: "Agent sign-in expired: Sign in again." } };
	await reopen(back);
	await look("Codex");
	expect(line()).toBe("Needs sign-in");
	expect(key()?.textContent).toBe("Sign in");
});

test("Sign in signs the agent in where it stands: the line says where it got, the teammate stays, and its models are a press away once the desk says", async () => {
	signInPolls = [{ state: "running", output: "", method: "agent" }, { state: "succeeded", output: "" }];
	await showPage();
	await look("Google Antigravity");
	await act(async () => key()!.click());
	await settle();
	expect(core().asked("backend.auth.start")).toEqual([{ backendId: "antigravity-acp", cols: expect.any(Number), rows: 24 }]);
	expect(line()).toBe("Finish in your browser");
	expect(key()?.textContent).toBe("Cancel");
	expect(key()?.getAttribute("aria-label")).toBe("Cancel signing in to Google Antigravity");
	signedIn("antigravity-acp");
	await wait(260);
	await settle();
	// Ready at once (owner, 2026-12-09): its models, no key, and the teammate where it was.
	expect(line()).toBe("Ready · Pick a model to switch");
	expect(key()).toBeUndefined();
	expect(modelNames()).toEqual(["Gemini 3.5 Pro"]);
	expect(dimmed()).toEqual(["Grok Build"]);
	expect(dotOn()).toEqual(["Claude Code"]);
	expect(core().asked("session.set_backend")).toEqual([]);
	await act(async () => model("Gemini 3.5 Pro").click());
	expect(core().asked("session.set_backend")).toEqual([{ personaId: "mack", backendId: "antigravity-acp", modelId: "gemini-3.5-pro" }]);
	await reopen();
	await look("Google Antigravity");
	expect(line()).toBe("Ready · Pick a model to switch");
	// Nothing of it reaches the conversation: no prompt, no card.
	expect(core().asked("session.prompt")).toEqual([]);
});

test("signed in, it says so with no key until the desk's list does: nothing reads ready before that", async () => {
	signInPolls = [{ state: "succeeded", output: "" }];
	await showPage();
	await look("Google Antigravity");
	await act(async () => key()!.click());
	await settle();
	await settle();
	expect(line()).toBe("Signed in");
	expect(key()).toBeUndefined();
	expect(models()).toEqual([]);
});

test("a sign-in runs the same when React mounts the page twice, as the dev window does", async () => {
	signInPolls = [{ state: "running", output: "", method: "agent" }];
	await showPage(entry(), roomModels, true);
	await look("Google Antigravity");
	await act(async () => key()!.click());
	await settle();
	// Started, polled, and never cancelled: the line says where it got.
	expect(core().asked("backend.auth.start")).toHaveLength(1);
	expect(core().asked("backend.auth.cancel")).toEqual([]);
	expect(line()).toBe("Finish in your browser");
});

test("Cancel ends a sign-in under way, leaving the page ends it too, looking elsewhere does not, and one that fails says so with Try again", async () => {
	await showPage();
	await look("Google Antigravity");
	await act(async () => key()!.click());
	await settle();
	expect(line()).toBe("Signing in");
	await act(async () => key()!.click());
	expect(core().asked("backend.auth.cancel")).toEqual([{ backendId: "antigravity-acp", id: "attempt-1" }]);
	expect(line()).toBe("Signed out");
	expect(key()?.textContent).toBe("Sign in");

	// Looked away and back: it went on meanwhile.
	await act(async () => key()!.click());
	await settle();
	await look("Codex");
	await look("Google Antigravity");
	expect(core().asked("backend.auth.cancel")).toHaveLength(1);
	expect(line()).toBe("Signing in");
	await act(async () => root.unmount());
	expect(core().asked("backend.auth.cancel")).toHaveLength(2);
	root = (await import("react-dom/client")).createRoot(container);

	signInPolls = [{ state: "failed", output: "", error: "Sign-in timed out. You can try again." }];
	await showPage();
	await look("Google Antigravity");
	await act(async () => key()!.click());
	await settle();
	await settle();
	expect(line()).toBe("Sign-in didn't finish");
	expect(stateLine()?.title).toBe("Sign-in timed out. You can try again.");
	expect(stateLine()?.getAttribute("data-tone")).toBe("danger");
	expect(key()?.textContent).toBe("Try again");
});

test("a terminal login opens in a sheet over the window, titled with the agent; the page is as it was, and closing the sheet is Cancel", async () => {
	signInPolls = [{ state: "running", output: "Paste code here if prompted > ", method: "terminal" }];
	await showPage();
	await look("Google Antigravity");
	await act(async () => key()!.click());
	await settle();
	await settle();
	const sheet = document.querySelector<HTMLElement>('[role="dialog"][aria-modal="true"]')!;
	expect(sheet.getAttribute("aria-label")).toBe("Sign in to Google Antigravity");
	expect(sheet.querySelector(".signin-sheet-title")?.textContent).toBe("Sign in to Google Antigravity");
	// Over the window, not in the pane.
	expect(container.contains(sheet)).toBe(false);
	expect(line()).toBe("Finish in the terminal");
	expect(key()?.textContent).toBe("Cancel");
	await act(async () => sheet.querySelector<HTMLButtonElement>('button[aria-label="Close"]')!.click());
	expect(core().asked("backend.auth.cancel")).toEqual([{ backendId: "antigravity-acp", id: "attempt-1" }]);
	expect(document.querySelector('[role="dialog"]')).toBeNull();
	expect(line()).toBe("Signed out");
});

test("a switch that did not land for want of a sign-in is signed in where it stands, then ready, the dot still on the agent the teammate went back to", async () => {
	signInPolls = [{ state: "succeeded", output: "" }];
	const back = entry("claude-acp");
	back.session = { ...back.session, agentSwitch: { backendId: "codex-acp", failure: "agent_auth", said: "Agent sign-in expired: Sign in again." } };
	await showPage(back);
	await look("Codex");
	expect(line()).toBe("Needs sign-in");
	expect(dimmed()).toEqual(["Google Antigravity", "Grok Build"]);
	await act(async () => key()!.click());
	await settle();
	await settle();
	expect(core().asked("backend.auth.start")).toEqual([{ backendId: "codex-acp", cols: expect.any(Number), rows: 24 }]);
	expect(line()).toBe("Ready · Pick a model to switch");
	expect(key()).toBeUndefined();
	expect(modelNames()).toEqual(["GPT-5.5", "GPT-5.5 Mini"]);
	expect(dotOn()).toEqual(["Claude Code"]);
	expect(core().asked("session.set_backend")).toEqual([]);
});

test("the last mark holds the other agents: less tested, ready ones a press away, a sign-in under Needs setup, and the not installed folded with their count", async () => {
	await showPage();
	await look("Other agents");
	expect(name()).toBe("Other agents");
	expect(line()).toBe("Less tested · Pick one to switch");
	expect(models()).toEqual([]);
	expect(labels()).toEqual(["Needs setup"]);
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
	expect(rowOf("Corust Agent").querySelector<HTMLElement>(".menu-row-words")?.title).toBe("Desk can't see it");
	expect(keyOf("Amp")?.textContent).toBe("Set up↗");
	// A ready one switches at once, on its own model, the dot on the last mark while it starts.
	backendAnswer = { kind: "hold" };
	await act(async () => rowOf("Kimi CLI").click());
	expect(core().asked("session.set_backend")).toEqual([{ personaId: "mack", backendId: "kimi" }]);
	expect(dotOn()).toEqual(["Other agents"]);
});

test("the last mark stands only when the desk lists other agents", async () => {
	listed = desk().filter((one) => agents.FIRST_CLASS.includes(one.id));
	await showPage();
	expect(tabs().map((one) => one.title)).toEqual(["Hotline Agent", "Claude Code", "Codex", "Google Antigravity", "Grok Build", "Muse Code"]);
	expect(container.querySelector(".agent-others")).toBeNull();
});

test("a teammate on one of the other agents: the dot is on the last mark, the page opens there, and that agent's in-use view stands over the list", async () => {
	const onKimi = entry("kimi");
	onKimi.session = { ...onKimi.session, models: [{ id: "k2", name: "Kimi K2" }], currentModelId: "k2" };
	await showPage(onKimi);
	expect(dotOn()).toEqual(["Other agents"]);
	expect(selected()).toBe("Other agents");
	expect(name()).toBe("Kimi CLI");
	expect(line()).toBe("In use");
	expect(model("Kimi K2").getAttribute("aria-checked")).toBe("true");
	expect(labels()).toEqual(["Effort", "Model", "Other agents", "Needs setup"]);
	// The one in use is the page itself, not a row of the list.
	expect(titles()).toEqual(["OpenCode", "Gemini CLI"]);
});

test("an agent never looked at here says Checking, offers no press, is dimmed, and settles to what its look found", async () => {
	listed = desk().map((one) => (one.id === "codex-acp" ? backend("codex-acp", "Codex", { checking: true }) : one));
	await showPage();
	expect(dimmed()).toEqual(["Codex", "Google Antigravity", "Grok Build"]);
	await look("Codex");
	expect(line()).toBe("Checking");
	expect(key()).toBeUndefined();
	expect(models()).toEqual([]);
	// Its look lands signed out: the list is read again and the page says so.
	listed = desk().map((one) => (one.id === "codex-acp" ? backend("codex-acp", "Codex", { signIn: true }) : one));
	await wait(2_100);
	await settle();
	expect(line()).toBe("Signed out");
	expect(key()?.textContent).toBe("Sign in");
	// Settled, the list is not read again.
	const reads = core().asked("backends.list").length;
	await wait(2_100);
	expect(core().asked("backends.list").length).toBe(reads);
}, 10_000);

test("a row still checking among the other agents is a step dimmer than its pressable peers", async () => {
	listed = desk().map((one) => (one.id === "kimi" ? backend("kimi", "Kimi CLI", { checking: true }) : one));
	await showPage();
	await look("Other agents");
	expect(rowOf("Kimi CLI").hasAttribute("data-checking")).toBe(true);
	expect(rowOf("Kimi CLI").getAttribute("aria-disabled")).toBe("true");
	const css = await Bun.file(new URL("../src/index.css", import.meta.url)).text();
	expect(css).toMatch(/\.agent-row\[data-checking\] \.menu-row-title \{\s*color: color-mix\(in oklab, var\(--ink-3\) 55%, var\(--ink-4\)\);/);
});

test("signed in with an API key, it says so, since the key is billed, and still says so once its models are a press away", async () => {
	signInPolls = [{ state: "running", output: "", method: "api-key" }, { state: "succeeded", output: "", method: "api-key" }];
	await showPage();
	await look("Google Antigravity");
	await act(async () => key()!.click());
	await wait(260);
	await settle();
	expect(line()).toBe("Signed in with API key");
	signedIn("antigravity-acp");
	await reopenList();
	expect(line()).toBe("Signed in with API key");
	expect(modelNames()).toEqual(["Gemini 3.5 Pro"]);
	expect(agents.failureWords({ kind: "agent_auth" }).words.split(" ").length).toBeLessThanOrEqual(5);
});
/** The desk's list read again with the page open. */
async function reopenList() {
	const { refreshRoomRead } = await import("../src/roomReads");
	await act(async () => refreshRoomRead("backends.list"));
	await settle();
}

test("Grok Build is one mark: a teammate stored on its old id, cursor, is on it, and cursor is never one of its own", async () => {
	listed = [...desk().map((one) => (one.id === "grok-build" ? backend("grok-build", "Grok Build") : one)), backend("cursor", "Cursor")];
	await showPage(entry("cursor"));
	expect(tabs().map((one) => one.title)).toEqual(["Hotline Agent", "Claude Code", "Codex", "Google Antigravity", "Grok Build", "Muse Code", "Other agents"]);
	expect(selected()).toBe("Grok Build");
	expect(dotOn()).toEqual(["Grok Build"]);
	expect(line()).toBe("In use");
	await look("Other agents");
	expect(titles()).not.toContain("Cursor");
	expect(agents.canonicalAgent("cursor")).toBe("grok-build");
});

test("Muse Code is one mark: the registry's own muse-code is read as it and is never a row of its own", async () => {
	listed = [...desk(), backend("muse-code", "Muse Code")];
	await showPage(entry("muse-code"));
	expect(tabs().filter((one) => one.title === "Muse Code")).toHaveLength(1);
	expect(selected()).toBe("Muse Code");
	expect(dotOn()).toEqual(["Muse Code"]);
	expect(line()).toBe("In use");
	await look("Other agents");
	expect(titles()).not.toContain("Muse Code");
	expect(agents.canonicalAgent("muse-code")).toBe("muse-acp");
});

test("Muse Code stands as every first-class agent does: ready lists its models, signed out signs in on its row, not installed sets up", async () => {
	await showPage();
	await look("Muse Code");
	expect(name()).toBe("Muse Code");
	expect(line()).toBe("Ready · Pick a model to switch");
	expect(modelNames()).toEqual(["muse-wonder-1.0"]);
	listed = desk().map((one) => (one.id === "muse-acp" ? backend("muse-acp", "Muse Code", { signIn: true }) : one));
	await reopen();
	expect(dimmed()).toContain("Muse Code");
	await look("Muse Code");
	expect(line()).toBe("Signed out");
	expect(key()?.textContent).toBe("Sign in");
	listed = desk().map((one) => (one.id === "muse-acp" ? backend("muse-acp", "Muse Code", { unavailable: "Not installed" }) : one));
	await reopen();
	await look("Muse Code");
	expect(line()).toBe("Not installed");
	expect(key()?.textContent).toBe("Set up↗");
});

/** The desk's list with Antigravity not installed. */
const agyMissing = () => desk().map((one) => (one.id === "antigravity-acp" ? backend("antigravity-acp", "Google Antigravity", { unavailable: "Not installed", models: one.models ?? [] }) : one));

test("Antigravity not installed is set up as every agent is: its reason, then Set up out to the docs, nothing asked of the desk", async () => {
	listed = agyMissing();
	await showPage();
	await look("Google Antigravity");
	expect(line()).toBe("Not installed");
	expect(key()?.textContent).toBe("Set up↗");
	const opened: string[] = [];
	const open = spyOn(native, "openLink").mockImplementation(async (url: string) => {
		opened.push(url);
	});
	await act(async () => key()!.click());
	await settle();
	open.mockRestore();
	expect(opened).toEqual([agents.SETUP_DOCS]);
	expect(line()).toBe("Not installed");
	expect(core().asked("session.set_backend")).toEqual([]);
});

test("an agent installed without the runtime its adapter needs says which, never that the desk can't see it", async () => {
	const needs = (runtime: string) => `Codex is installed, but it needs ${runtime}, which is not on this computer.`;
	listed = desk().map((one) => (one.id === "codex-acp" ? backend("codex-acp", "Codex", { unavailable: needs("Node.js") }) : one));
	await showPage();
	await look("Codex");
	expect(line()).toBe("Needs Node.js");
	expect(key()?.textContent).toBe("Set up↗");
	expect(models()).toEqual([]);
	listed = desk().map((one) => (one.id === "codex-acp" ? backend("codex-acp", "Codex", { unavailable: needs("uv") }) : one));
	await reopen();
	await look("Codex");
	expect(line()).toBe("Needs uv");
});

test("a sign-in the desk says is done at the desk is said calmly as the state line, with no key", async () => {
	signInRefusal = "Sign in at the desk.";
	await showPage();
	await look("Google Antigravity");
	await act(async () => key()!.click());
	await settle();
	expect(line()).toBe("Sign in at the desk");
	expect(stateLine()?.hasAttribute("data-tone")).toBe(false);
	expect(key()).toBeUndefined();
	expect(agents.atTheDesk("Set up at the desk")).toBeNull();
	expect(agents.atTheDesk("Download failed")).toBeNull();
});

test("the in-use view has Permissions under the effort: the agent's own mode in a picker's menu, sent once; an agent looked at, or one with no modes, has none", async () => {
	const moded = entry();
	moded.session = { ...moded.session, modes: [{ id: "default", name: "Ask first" }, { id: "plan", name: "Plan" }, { id: "bypassPermissions", name: "Always approve" }], currentModeId: "default", modeLabel: "Claude mode" };
	await showPage(moded);
	expect(labels()).toEqual(["Effort", "Permissions", "Model"]);
	const picker = container.querySelector<HTMLButtonElement>('.agent-permissions button[aria-label="Claude mode"]')!;
	expect(container.querySelector(".agent-permissions .group-row-title")?.textContent).toBe("Claude mode");
	expect(container.querySelector(".agent-permissions .group-row-detail")?.textContent).toBe("Managed by Claude Code");
	expect(picker.title).toBe("Ask first");
	// Never a row of one-press keys: the modes are in the picker's menu.
	expect(container.querySelectorAll(".agent-permissions button")).toHaveLength(1);
	await act(async () => picker.click());
	const plan = [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((item) => item.textContent?.includes("Plan"))!;
	await act(async () => plan.click());
	expect(core().asked("session.set_mode")).toEqual([{ personaId: "mack", modeId: "plan" }]);
	// A teammate arrives on another agent in its default mode: none is offered before.
	await look("Codex");
	expect(container.querySelector(".agent-permissions")).toBeNull();
	// The word "Runtime" is gone; with no label of its own the row is Mode.
	const plain = entry();
	plain.session = { ...plain.session, modes: [{ id: "default", name: "Ask first" }] };
	await reopen(plain);
	expect(container.querySelector(".agent-permissions .group-row-title")?.textContent).toBe("Mode");
	await reopen(entry());
	expect(container.querySelector(".agent-permissions")).toBeNull();
	expect(labels()).toEqual(["Effort", "Model"]);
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
	const source = await Bun.file(new URL("../src/components/AgentRowSignIn.tsx", import.meta.url)).text();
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

