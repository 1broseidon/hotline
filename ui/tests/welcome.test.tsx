import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { BackendChoice, ConfigChoice, Provider, Welcome as WelcomeState } from "../src/generated/contract";
import { installDom } from "./dom";

// The setup wizard (owner's pick, deck B, 2026-12-09): a greeting, then
// "Get an agent ready" on the Agent page's own rows and sign-ins, then
// "Meet your first teammate". Each screen one job and one lit key; what is
// done comes from what the desk says, never a stored flag.

Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }) } });
const { replaceDesks, setActiveDesk, wireFor } = await import("../src/desks");
const agents = await import("../src/agents");
const native = await import("../src/native");
const { NAMES } = await import("../src/names");
const { FIRST_GOAL } = await import("../src/goals");

/** The desk's agents, as `backends.list` answers. */
let listed: BackendChoice[] = [];
/** What `welcome` answers. */
let welcome: WelcomeState;
/** What `backend.auth.poll` answers, in turn; the last again once they run out. */
let signInPolls: { state: "running" | "succeeded" | "failed"; output: string; method?: "agent" | "terminal" | "api-key" }[] = [];
/** What `credential.login_status` answers. */
let loginStatus: Record<string, unknown> = { state: "pending" };

class FakeCore {
	static readonly OPEN = 1;
	static all: FakeCore[] = [];
	readyState = 1;
	sent: Record<string, unknown>[] = [];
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
			if (frame["cmd"] === "backend.auth.poll") {
				const status = signInPolls.length > 1 ? signInPolls.shift() : signInPolls[0];
				this.reply({ id: frame["id"], ok: true, result: status });
				return;
			}
			const draft = (frame["params"] as { draft?: { name: string } } | undefined)?.draft;
			const answers: Record<string, unknown> = {
				"client.hello": { capabilities: ["threads2"] },
				welcome,
				"backends.list": listed,
				"providers.list": providers,
				"backend.auth.start": { id: "attempt-1" },
				"credential.login": { loginId: "login-1", userCode: "", verificationUri: "https://auth.openai.com/x" },
				"credential.login_status": loginStatus,
				"persona.create": draft === undefined ? null : { id: "p1", name: draft.name },
				"avatar.preview": { svg: PREVIEW },
			};
			this.reply({ id: frame["id"], ok: true, result: answers[String(frame["cmd"])] ?? null });
		});
	}
	asked(cmd: string) {
		return this.sent.filter((frame) => frame["cmd"] === cmd).map((frame) => frame["params"]);
	}
	commands() {
		return this.sent.flatMap((frame) => ("cmd" in frame ? [String(frame["cmd"])] : []));
	}
	close() {
		this.readyState = 3;
		this.onclose?.();
	}
}
const core = () => FakeCore.all[0]!;
/** What the desk answers `avatar.preview` with here: an SVG, as it draws one. */
const PREVIEW = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" fill="#0a273a"/></svg>';
/** The seeds the new teammate form asked faces for, apart from the greeting's own (HelloLooks `hello-*`). */
const formSeeds = () => (core().asked("avatar.preview") as { seed: string }[]).map((one) => one.seed).filter((seed) => !seed.startsWith("hello-"));

const provider = (id: string, name: string, kinds: Provider["credentialKinds"], does: Provider["does"] = ["chat"]): Provider => ({ id, name, credentialKinds: kinds, modelDiscovery: true, does });
/** Two services with a sign-in, two with a key only, as the desk lists them (models.rs WIRING): one only chats, one also draws and speaks. */
const allProviders = (): Provider[] => [
	provider("anthropic", "Anthropic", ["api_key"]),
	provider("google", "Google", ["api_key"], ["chat", "images", "voice"]),
	provider("openai-codex", "ChatGPT", ["oauth"], ["chat", "images", "voice"]),
	provider("xai", "xAI", ["oauth", "api_key"], ["chat", "images", "voice"]),
];
/** What `providers.list` answers. */
let providers: Provider[] = [];
const backend = (id: string, name: string, more: Partial<BackendChoice> = {}): BackendChoice => ({ id, name, description: "", ...more });
/** Two ready (Claude Code, Codex), Antigravity not installed, Grok Build signed out, one other agent ready. */
const twoReady = (): BackendChoice[] => [
	backend("hotline", "Hotline Agent"),
	backend("claude-acp", "Claude Code", { models: [{ id: "opus", name: "Opus 5.5" }] }),
	backend("codex-acp", "Codex"),
	backend("antigravity-acp", "Google Antigravity", { unavailable: "Not installed" }),
	backend("grok-build", "Grok Build", { signIn: true }),
	backend("kimi", "Kimi CLI"),
];
/** Nothing ready: Claude Code signed out, the rest not installed. */
const noneReady = (): BackendChoice[] => [
	backend("hotline", "Hotline Agent"),
	backend("claude-acp", "Claude Code", { signIn: true }),
	backend("codex-acp", "Codex", { unavailable: "Not installed" }),
	backend("antigravity-acp", "Google Antigravity", { unavailable: "Not installed" }),
	backend("grok-build", "Grok Build", { unavailable: "Not installed" }),
];
const gpt: ConfigChoice = { id: "openai/gpt-5.5", name: "GPT-5.5", group: "ChatGPT" };
const fresh = (more: Partial<WelcomeState> = {}): WelcomeState => ({ providers: [], harnesses: [], defaultBackendId: "hotline", canRun: false, teammates: 0, setUp: false, ...more });

let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
let created: string[];
let serverAsked: number;

beforeEach(async () => {
	FakeCore.all = [];
	listed = twoReady();
	providers = allProviders();
	welcome = fresh();
	signInPolls = [{ state: "running", output: "" }];
	loginStatus = { state: "pending" };
	created = [];
	serverAsked = 0;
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

async function show({ models = [] as ConfigChoice[], server = true, strict = false } = {}) {
	const { Welcome } = await import("../src/components/Welcome");
	const { StrictMode } = await import("react");
	const page = <Welcome models={models} onCreated={(id) => created.push(id)} onConnectServer={server ? () => (serverAsked += 1) : null} />;
	await act(async () => {
		root.render(strict ? <StrictMode>{page}</StrictMode> : page);
	});
	await settle();
	await settle();
}
const settle = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });
const wait = (ms: number) => act(async () => { await new Promise((resolve) => setTimeout(resolve, ms)); });
const text = () => container.textContent ?? "";
/** What is in sight: not inside anything hidden. */
const seen = <E extends Element>(list: Iterable<E>) => [...list].filter((one) => one.closest("[hidden]") === null);
const heading = () => seen(container.querySelectorAll(".wz-heading"))[0]?.textContent;
const buttons = () => seen(container.querySelectorAll<HTMLButtonElement>("button"));
const button = (words: string) => {
	const found = buttons().find((one) => one.textContent === words);
	if (found === undefined) throw new Error(`No ${words} key in: ${text()}`);
	return found;
};
const press = (words: string) => act(async () => button(words).click());
const primary = () => seen(container.querySelectorAll<HTMLButtonElement>(".btn-primary"))[0];
const labels = () => seen(container.querySelectorAll(".menu-label")).map((one) => one.textContent);
const rows = () => seen(container.querySelectorAll<HTMLElement>(".agent-row"));
const titles = () => rows().map((one) => one.querySelector(".menu-row-title")?.textContent);
const rowOf = (title: string) => rows().find((one) => one.querySelector(".menu-row-title")?.textContent === title)!;
const lineOf = (title: string) => rowOf(title).querySelector(".menu-row-under")?.textContent;
const keyOf = (title: string) => rowOf(title).querySelector<HTMLButtonElement>(".set-key");
/** Hotline Agent's card at the head of step 1 while nothing is ready. */
const card = () => seen(container.querySelectorAll<HTMLElement>(".wz-card"))[0];
const cardLine = () => card()?.querySelector(".menu-row-under")?.textContent;
/** The card's pills, by what each says to a screen reader. */
const pills = () => [...(card()?.querySelectorAll<HTMLButtonElement>(".wz-pill") ?? [])].map((one) => one.getAttribute("aria-label"));
const pill = (label: string) => {
	const found = card()?.querySelector<HTMLButtonElement>(`.wz-pill[aria-label="${label}"]`);
	if (found == null) throw new Error(`No ${label} pill in: ${text()}`);
	return found;
};
const lead = () => seen(container.querySelectorAll(".wz-lead"))[0]?.textContent;
/** What step 1 shows, top to bottom: the card, labels, rows by name, the rule. */
const order = () =>
	seen(container.querySelectorAll(".wz-rows > *")).map((one) =>
		one.classList.contains("wz-card") ? "card" : one.classList.contains("menu-label") ? one.textContent : one.tagName === "HR" ? "rule" : one.querySelector(".menu-row-title")?.textContent,
	);
/** Hotline Agent's connect sheet over step 1, outside the step's own tree, and what is in it. */
const sheet = () => document.querySelector<HTMLElement>('[role="dialog"][aria-label="Connect Hotline Agent"]');
const sheetLead = () => sheet()?.querySelector(".wz-others-lead")?.textContent;
const sheetText = () => sheet()?.textContent ?? "";
const sheetTitles = () => [...(sheet()?.querySelectorAll(".menu-row .menu-row-title") ?? [])].map((one) => one.textContent);
const sheetRow = (title: string) => [...sheet()!.querySelectorAll<HTMLElement>(".menu-row")].find((one) => one.querySelector(".menu-row-title")?.textContent === title)!;
const sheetFoot = () => [...(sheet()?.querySelectorAll<HTMLButtonElement>(".wz-others-foot button") ?? [])].map((one) => one.textContent);
const inSheet = (words: string) => {
	const found = [...(sheet()?.querySelectorAll<HTMLButtonElement>("button") ?? [])].find((one) => one.textContent === words);
	if (found === undefined) throw new Error(`No ${words} key in the sheet: ${sheetText()}`);
	return found;
};
const tap = (key: HTMLElement) => act(async () => key.click());
const pressEscape = () =>
	act(async () => {
		document.activeElement!.dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true }) as unknown as Event);
	});
/** Add on Hotline Agent's row, pressed with the focus on it, as the keyboard would. */
async function add() {
	const key = keyOf("Hotline Agent")!;
	key.focus();
	await tap(key);
	await settle();
	return key;
}
/** The word a ready row ends with, beside its tick. */
const readyWord = (row: Element | undefined) => row?.querySelector(".wz-ready-word")?.textContent ?? null;
/** Each group's rows, in order, as the step shows them. */
const groups = () => {
	const out: Record<string, string[]> = {};
	let at = "";
	for (const node of seen(container.querySelectorAll(".wz-rows > *"))) {
		if (node.classList.contains("menu-label")) at = node.textContent ?? "";
		else if (node.matches(".agent-row, .wz-option")) out[at] = [...(out[at] ?? []), node.querySelector(".menu-row-title")?.textContent ?? ""];
	}
	return out;
};
async function toAgents(options: Parameters<typeof show>[0] = {}) {
	await show(options);
	await press("Start");
	await settle();
	await settle();
}

describe("the greeting", () => {
	test("the team shows up: six faces the desk draws over the mark, one line and one key, a server as the quieter way in; Start goes to step 1 and Back returns", async () => {
		await show();
		expect(container.querySelector("h1")?.textContent).toBe("Welcome to Hotline");
		expect(lead()).toBe("Your own assistant team");
		const faces = [...container.querySelectorAll<HTMLImageElement>(".wz-member-face > img")];
		expect(faces).toHaveLength(6);
		expect(faces.every((face) => face.src.startsWith("data:image/svg+xml"))).toBe(true);
		expect(core().asked("avatar.preview")).toHaveLength(6);
		expect(new Set(core().asked("avatar.preview").map((params) => (params as { seed: string }).seed)).size).toBe(6);
		expect(container.querySelector(".wz-gathering .wz-live-mark")).not.toBeNull();
		expect(document.activeElement?.textContent).toBe("Start");
		expect(document.activeElement?.className).toContain("wz-key");
		expect(text()).toContain("Already use Hotline?");
		expect(button("Connect a server").className).not.toContain("btn-primary");
		await press("Connect a server");
		expect(serverAsked).toBe(1);
		expect(text()).toContain("Welcome to Hotline");
		await press("Start");
		expect(heading()).toBe("You're ready to go");
		expect(document.activeElement?.textContent).toBe("You're ready to go");
		await press("Back");
		expect(text()).toContain("Welcome to Hotline");
	});

	test("a desk on another computer has nothing to choose between: no other desk to connect to", async () => {
		await show({ server: false });
		expect(text()).toContain("Welcome to Hotline");
		expect(text()).not.toContain("Already use Hotline?");
		expect(buttons().map((one) => one.textContent)).toEqual(["Start"]);
	});
});

describe("step 1, get an agent ready", () => {
	test("two ready: the step says so and names them; done under Ready, everything to press under Optional, Hotline Agent a row with Add; Continue lit", async () => {
		await toAgents();
		expect(text()).toContain("1 of 2");
		expect(heading()).toBe("You're ready to go");
		expect(lead()).toBe("Claude Code and Codex found");
		expect(order()).toEqual(["Ready", "Claude Code", "Codex", "Optional", "Hotline Agent", "Google Antigravity", "Grok Build", "Other agents"]);
		expect(groups()).toEqual({ Ready: ["Claude Code", "Codex"], Optional: ["Hotline Agent", "Google Antigravity", "Grok Build"] });
		// No card while something is ready: Hotline Agent is an ordinary row, its accounts behind Add, in a sheet.
		expect(card()).toBeUndefined();
		expect(lineOf("Hotline Agent")).toBe("API key or compatible subscription");
		expect(keyOf("Hotline Agent")?.textContent).toBe("Add");
		expect(keyOf("Hotline Agent")?.getAttribute("aria-haspopup")).toBe("dialog");
		expect(text()).not.toContain("Connect with");
		expect(sheet()).toBeNull();
		// A ready row says what it is beside its tick, nothing to press; the tick alone says it to a screen reader.
		// The person's own were detected on this machine; the group says they are ready.
		expect(readyWord(rowOf("Claude Code"))).toBe("Detected");
		expect(readyWord(rowOf("Codex"))).toBe("Detected");
		expect(rowOf("Codex").querySelector(".wz-ready-word")?.getAttribute("aria-hidden")).toBe("true");
		expect(rowOf("Codex").querySelector('.agent-check[aria-label="Detected"]')).not.toBeNull();
		expect(rowOf("Codex").querySelector("button")).toBeNull();
		expect(readyWord(rowOf("Grok Build"))).toBeNull();
		expect(lineOf("Google Antigravity")).toBe("Not installed");
		expect(keyOf("Google Antigravity")?.textContent).toBe("Set up↗");
		expect(lineOf("Grok Build")).toBe("Signed out");
		expect(keyOf("Grok Build")?.textContent).toBe("Sign in");
		expect(text()).toContain("Best effort");
		// The rest are only startable, never counted as ready.
		expect(text()).not.toContain("1 ready");
		expect(primary()?.textContent).toBe("Continue");
		expect(primary()?.disabled).toBe(false);
	});

	test("Add opens Hotline Agent's sheet on its accounts: sign-ins as rows with Sign in, then API key; one way out; the step behind holds", async () => {
		await toAgents();
		const before = order();
		const key = await add();
		expect(sheet()).not.toBeNull();
		expect(sheet()!.getAttribute("aria-modal")).toBe("true");
		expect(document.activeElement).toBe(sheet());
		expect(sheet()!.querySelector(".wz-others-title")?.textContent).toBe("Connect Hotline Agent");
		expect(sheetLead()).toBe("Direct calls on your account");
		expect(sheetTitles()).toEqual(["ChatGPT", "xAI", "Use an API key"]);
		expect(sheetRow("ChatGPT").querySelector(".menu-row-under")?.textContent).toBe("Your ChatGPT plan");
		expect(sheetRow("xAI").querySelector(".menu-row-under")?.textContent).toBe("SuperGrok or X Premium+");
		expect(sheetRow("ChatGPT").querySelector("button")?.getAttribute("aria-label")).toBe("Sign in to ChatGPT");
		expect(sheetRow("ChatGPT").querySelector("button")?.textContent).toBe("Sign in");
		expect(sheetFoot()).toEqual(["Cancel"]);
		// Nothing is asked of the desk until a service is picked.
		expect(core().commands().filter((cmd) => cmd.startsWith("credential."))).toEqual([]);
		// The step behind is as it was.
		expect(order()).toEqual(before);
		expect(heading()).toBe("You're ready to go");
		// Cancel, Escape and a press on the scrim each close it, the focus back on Add.
		await tap(inSheet("Cancel"));
		await settle();
		expect(sheet()).toBeNull();
		expect(document.activeElement).toBe(key);
		await add();
		await pressEscape();
		await settle();
		expect(sheet()).toBeNull();
		expect(document.activeElement).toBe(key);
		await add();
		await act(async () => {
			sheet()!.parentElement!.dispatchEvent(new window.MouseEvent("mousedown", { bubbles: true }) as unknown as Event);
		});
		await settle();
		expect(sheet()).toBeNull();
		expect(document.activeElement).toBe(key);
		expect(order()).toEqual(before);
	});

	test("a sign-in in the sheet: its own page, Back to the accounts cancelling it, Escape too; connected, the sheet closes by itself and Hotline Agent stands under Ready", async () => {
		await toAgents();
		await add();
		await tap(inSheet("Sign in"));
		await settle();
		await settle();
		expect(sheetLead()).toBe("ChatGPT");
		expect(core().asked("credential.login")).toEqual([{ providerId: "openai-codex" }]);
		expect(sheetText()).toContain("Open ChatGPT sign-in");
		// One way out, on the foot, for the sign-in under way; the head names the service, so no label repeats it.
		expect(sheetFoot()).toEqual(["Back"]);
		expect(sheet()!.querySelectorAll(".set-rule")).toHaveLength(0);
		await tap(inSheet("Back"));
		await settle();
		expect(sheetLead()).toBe("Direct calls on your account");
		expect(core().asked("credential.login_cancel")).toEqual([{ loginId: "login-1" }]);
		// Closing with a sign-in under way cancels it too.
		await tap(inSheet("Sign in"));
		await settle();
		await settle();
		await pressEscape();
		await settle();
		expect(sheet()).toBeNull();
		expect(core().asked("credential.login_cancel")).toHaveLength(2);

		await add();
		await tap(inSheet("Sign in"));
		await settle();
		await settle();
		// The desk says it is done; the room's models follow. Until they do the sheet stays, saying nothing of its own.
		loginStatus = { state: "done", credential: { id: "c1", providerId: "openai-codex", label: "ChatGPT", kind: "oauth" } };
		welcome = fresh({ providers: ["ChatGPT"], canRun: true });
		await wait(2_100);
		await settle();
		expect(sheet()).not.toBeNull();
		expect(heading()).toBe("You're ready to go");
		expect(lead()).toBe("Claude Code and Codex found");
		await show({ models: [gpt] });
		await settle();
		expect(sheet()).toBeNull();
		// The step reads itself afresh: Hotline Agent first under Ready, connected; the title takes the focus, its Add gone.
		expect(lead()).toBe("3 agents ready");
		expect(groups()).toEqual({ Ready: ["Hotline Agent", "Claude Code", "Codex"], Optional: ["Google Antigravity", "Grok Build"] });
		expect(lineOf("Hotline Agent")).toBe("GPT-5.5 · ChatGPT");
		expect(readyWord(rowOf("Hotline Agent"))).toBe("Connected");
		expect(keyOf("Hotline Agent")).toBeNull();
		expect(document.activeElement?.textContent).toBe("You're ready to go");
	});

	// The lead names what was found: one or two by name, more as a count, and a pair too long to say in five words as a count too.
	test.each([
		[["claude-acp"], "Claude Code found"],
		[["claude-acp", "codex-acp", "grok-build"], "3 agents ready"],
		[["antigravity-acp", "grok-build"], "2 agents ready"],
	])("ready %p: the lead says %p", async (ids, words) => {
		listed = noneReady().map((one) => (ids.includes(one.id) ? backend(one.id, one.name) : one));
		await toAgents();
		expect(heading()).toBe("You're ready to go");
		expect(lead()).toBe(words);
		expect(groups()["Ready"]).toEqual(listed.filter((one) => ids.includes(one.id)).map((one) => one.name));
	});

	test("none ready: not an error; the card leads in the accent with its sign-ins, and Continue waits, grey", async () => {
		listed = noneReady();
		await toAgents();
		expect(heading()).toBe("Get an agent ready");
		expect(lead()).toBe("One is enough to start");
		expect(order()).toEqual(["card", "Your own agents", "Claude Code", "Codex", "Google Antigravity", "Grok Build"]);
		expect(card()?.getAttribute("aria-label")).toBe("Hotline Agent");
		expect(card()?.hasAttribute("data-asking")).toBe(true);
		expect(card()?.textContent).toContain("Connect with");
		expect(titles()).not.toContain("Hotline Agent");
		expect(cardLine()).toBe("API key or compatible subscription");
		expect(labels()).toEqual(["Your own agents"]);
		expect(groups()).toEqual({ "Your own agents": ["Claude Code", "Codex", "Google Antigravity", "Grok Build"] });
		expect(pills()).toEqual(["Connect with ChatGPT", "Connect with xAI", "Use an API key"]);
		expect(primary()?.disabled).toBe(true);
		expect(text()).not.toContain("Other agents");
	});

	test("a sign-in lands on its row in place, under StrictMode as the dev window mounts: tick, Signed in, key gone, nothing moves", async () => {
		listed = noneReady().map((one) => (one.id === "codex-acp" ? backend("codex-acp", "Codex", { signIn: true }) : one));
		signInPolls = [{ state: "running", output: "", method: "agent" }];
		await toAgents({ strict: true });
		const before = titles();
		expect(primary()?.disabled).toBe(true);
		await act(async () => keyOf("Codex")!.click());
		await settle();
		await settle();
		expect(core().asked("backend.auth.start")).toEqual([{ backendId: "codex-acp", cols: expect.any(Number), rows: 24 }]);
		expect(core().asked("backend.auth.cancel")).toEqual([]);
		expect(lineOf("Codex")).toBe("Finish in your browser");
		expect(keyOf("Codex")?.textContent).toBe("Cancel");

		// Signed in: the desk's list says so too, and the row stays where it stood.
		signInPolls = [{ state: "succeeded", output: "" }];
		listed = listed.map((one) => (one.id === "codex-acp" ? { ...one, signIn: false } : one));
		await wait(260);
		await settle();
		await settle();
		expect(titles()).toEqual(before);
		expect(groups()["Your own agents"]).toContain("Codex");
		expect(lineOf("Codex")).toBe("Signed in");
		expect(keyOf("Codex")).toBeNull();
		expect(rowOf("Codex").querySelector('[aria-label="Signed in"]')).not.toBeNull();
		// Its line already says so: no second word by the tick.
		expect(readyWord(rowOf("Codex"))).toBeNull();
		// The step keeps the look it opened with: the card still leads.
		expect(order()[0]).toBe("card");
		expect(primary()?.disabled).toBe(false);
		expect(text()).toContain("One is enough to start");
		expect(core().asked("backend.auth.cancel")).toEqual([]);
	});

	test("a terminal login opens in the sheet over the window, and Escape closes it, cancelling", async () => {
		signInPolls = [{ state: "running", output: "Paste code here if prompted > ", method: "terminal" }];
		await toAgents();
		await act(async () => keyOf("Grok Build")!.click());
		await settle();
		await settle();
		const sheet = document.querySelector<HTMLElement>('[role="dialog"][aria-modal="true"]')!;
		expect(sheet.getAttribute("aria-label")).toBe("Sign in to Grok Build");
		expect(lineOf("Grok Build")).toBe("Finish in the terminal");
		await act(async () => {
			sheet.dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true }) as unknown as Event);
		});
		expect(core().asked("backend.auth.cancel")).toEqual([{ backendId: "grok-build", id: "attempt-1" }]);
		// Gone; the other agents' sheet, closed, stays hidden in the page.
		expect(document.querySelector('[role="dialog"][aria-modal="true"]')).toBeNull();
		expect(document.querySelector('[aria-label="Sign in to Grok Build"]')).toBeNull();
		expect(lineOf("Grok Build")).toBe("Signed out");
	});

	test("Set up opens the docs, outside the window, and asks the desk to install nothing", async () => {
		await toAgents();
		const opened: string[] = [];
		const open = spyOn(native, "openLink").mockImplementation(async (url: string) => {
			opened.push(url);
		});
		await act(async () => keyOf("Google Antigravity")!.click());
		await settle();
		open.mockRestore();
		expect(opened).toEqual([agents.SETUP_DOCS]);
		expect(core().commands().filter((cmd) => /setup|install|update/.test(cmd))).toEqual([]);
		expect(lineOf("Google Antigravity")).toBe("Not installed");
	});

	test("the card's pills come from the desk's services: the sign-ins in their order, then API key when some service takes only a key", async () => {
		listed = noneReady();
		await toAgents();
		expect(pills()).toEqual(["Connect with ChatGPT", "Connect with xAI", "Use an API key"]);
		expect([...card()!.querySelectorAll(".wz-pill")].map((one) => one.textContent)).toEqual(["ChatGPT", "xAI", "API key"]);
		// The card is not a key: only its pills are.
		expect(card()!.matches("button, [tabindex]")).toBe(false);
	});

	test("with only sign-in services the card has no API key pill", async () => {
		providers = allProviders().filter((one) => one.credentialKinds.includes("oauth"));
		listed = noneReady();
		await toAgents();
		expect(pills()).toEqual(["Connect with ChatGPT", "Connect with xAI"]);
	});

	test("a pill on the card opens the sheet on that service: Back goes to the accounts, Cancel back to the pill; connected, the step turns ready", async () => {
		listed = noneReady();
		await toAgents();
		const chatgpt = pill("Connect with ChatGPT");
		expect(chatgpt.getAttribute("aria-haspopup")).toBe("dialog");
		chatgpt.focus();
		await tap(chatgpt);
		await settle();
		await settle();
		expect(sheetLead()).toBe("ChatGPT");
		expect(core().asked("credential.login")).toEqual([{ providerId: "openai-codex" }]);
		expect(sheetFoot()).toEqual(["Back"]);
		// The step behind is as it was.
		expect(heading()).toBe("Get an agent ready");
		await tap(inSheet("Back"));
		await settle();
		expect(sheetLead()).toBe("Direct calls on your account");
		expect(core().asked("credential.login_cancel")).toEqual([{ loginId: "login-1" }]);
		await tap(inSheet("Cancel"));
		await settle();
		expect(sheet()).toBeNull();
		expect(document.activeElement).toBe(chatgpt);
		expect(pills()).toHaveLength(3);

		await tap(pill("Connect with ChatGPT"));
		await settle();
		await settle();
		loginStatus = { state: "done", credential: { id: "c1", providerId: "openai-codex", label: "ChatGPT", kind: "oauth" } };
		welcome = fresh({ providers: ["ChatGPT"], canRun: true });
		await wait(2_100);
		await show({ models: [gpt] });
		await settle();
		expect(sheet()).toBeNull();
		// Ready now: a row like any ready one, first under Ready, the model it runs on its line; no card, no pills.
		expect(heading()).toBe("You're ready to go");
		expect(lead()).toBe("Hotline Agent is connected");
		expect(card()).toBeUndefined();
		expect(groups()).toEqual({ Ready: ["Hotline Agent"], Optional: ["Claude Code", "Codex", "Google Antigravity", "Grok Build"] });
		expect(lineOf("Hotline Agent")).toBe("GPT-5.5 · ChatGPT");
		expect(readyWord(rowOf("Hotline Agent"))).toBe("Connected");
		expect(rowOf("Hotline Agent").querySelector('.agent-check[aria-label="Connected"]')).not.toBeNull();
		expect(text()).not.toContain("Connect with");
		expect(primary()?.disabled).toBe(false);
		expect(document.activeElement?.textContent).toBe("You're ready to go");
	});

	test("API key opens the sheet on the services that take a key; one picked asks for its key, Back one page at a time; closing keeps nothing typed", async () => {
		listed = noneReady();
		await toAgents();
		await tap(pill("Use an API key"));
		await settle();
		expect(sheetLead()).toBe("Pick a provider");
		expect(sheetTitles()).toEqual(["Anthropic", "Google"]);
		// Every service chats: a row says only what it does past that.
		expect(sheetRow("Anthropic").querySelector(".menu-row-under")).toBeNull();
		expect(sheetRow("Google").querySelector(".menu-row-under")?.textContent).toBe("Chat · Images · Voice");
		expect(sheetFoot()).toEqual(["Back"]);
		await tap(sheetRow("Anthropic"));
		await settle();
		expect(sheetLead()).toBe("Anthropic");
		const secret = sheet()!.querySelector<HTMLInputElement>("input#key-secret")!;
		expect(secret).not.toBeNull();
		// The key and the way out on one row: Back beside Save key, the note between.
		expect(sheetFoot()).toEqual(["Back", "Save key"]);
		expect(sheet()!.querySelector(".wz-others-foot")?.textContent).toContain("Kept in the keychain");
		await tap(inSheet("Back"));
		expect(sheetLead()).toBe("Pick a provider");
		await tap(inSheet("Back"));
		expect(sheetLead()).toBe("Direct calls on your account");
		await tap(inSheet("Use an API key"));
		await tap(sheetRow("Anthropic"));
		await settle();
		// A key half typed, then Escape: the sheet closes and nothing is saved.
		await act(async () => {
			const input = sheet()!.querySelector<HTMLInputElement>("input#key-secret")!;
			Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value")!.set!.call(input, "sk-ant-half");
			input.dispatchEvent(new window.Event("input", { bubbles: true }) as unknown as Event);
		});
		await pressEscape();
		await settle();
		expect(sheet()).toBeNull();
		expect(core().commands().filter((cmd) => cmd.startsWith("credential."))).toEqual([]);
		expect(heading()).toBe("Get an agent ready");
	});

	test("the card holds while the step is on screen: connected meanwhile, it turns ready only when the step opens again", async () => {
		listed = noneReady();
		await toAgents();
		expect(card()!.hasAttribute("data-asking")).toBe(true);
		// The room's models arrive with the step open: neither the card nor the step's look changes under the pointer.
		await show({ models: [gpt] });
		expect(heading()).toBe("Get an agent ready");
		expect(card()!.hasAttribute("data-asking")).toBe(true);
		expect(lead()).toBe("One is enough to start");
		expect(pills()).toHaveLength(3);
		// Continue says what is true at once.
		expect(primary()?.disabled).toBe(false);
		await press("Back");
		await press("Start");
		await settle();
		expect(card()).toBeUndefined();
		expect(heading()).toBe("You're ready to go");
		expect(lead()).toBe("Hotline Agent is connected");
		expect(lineOf("Hotline Agent")).toBe("GPT-5.5 · ChatGPT");
		expect(pills()).toEqual([]);
	});

	test("Hotline Agent connected and two of the person's own ready: all three under Ready, Hotline Agent first, counted in the lead", async () => {
		await toAgents({ models: [gpt] });
		expect(heading()).toBe("You're ready to go");
		expect(lead()).toBe("3 agents ready");
		expect(order()).toEqual(["Ready", "Hotline Agent", "Claude Code", "Codex", "Optional", "Google Antigravity", "Grok Build", "Other agents"]);
		expect(card()).toBeUndefined();
		expect(readyWord(rowOf("Hotline Agent"))).toBe("Connected");
		expect(keyOf("Hotline Agent")).toBeNull();
		expect(readyWord(rowOf("Claude Code"))).toBe("Detected");
	});

	test("a service with more than one way in lists them under the head alone: no label over them", async () => {
		listed = noneReady();
		await toAgents();
		await act(async () => pill("Connect with xAI").click());
		await settle();
		expect(sheetLead()).toBe("xAI");
		expect(sheet()!.querySelectorAll(".set-rule")).toHaveLength(0);
		expect(sheetText()).toContain("SuperGrok or X Premium+");
		expect(sheetText()).toContain("Paste a key");
	});

	test("ready ones first among the person's own, in the page's order otherwise", async () => {
		listed = noneReady().map((one) => (one.id === "grok-build" ? backend("grok-build", "Grok Build") : one));
		await toAgents();
		expect(groups()).toEqual({ Ready: ["Grok Build"], Optional: ["Hotline Agent", "Claude Code", "Codex", "Google Antigravity"] });
	});
});

describe("step 1, the other agents", () => {
	/** The first-class agents, then other agents as a desk lists them: two to start, one signed out, two of the person's own not installed; most with a site. */
	const withOthers = (): BackendChoice[] => [
		...twoReady().filter((one) => one.id !== "kimi"),
		backend("amp", "Amp", { link: "https://ampcode.com/" }),
		backend("droid", "Factory Droid", { signIn: true, link: "https://factory.ai/product/cli" }),
		backend("gemini", "Gemini CLI", { unavailable: "Not installed", link: "https://github.com/google-gemini/gemini-cli" }),
		backend("kimi", "Kimi CLI"),
		backend("opencode", "OpenCode", { unavailable: "Not installed", link: "https://opencode.ai/" }),
		// A link the desk would never send: the window opens none of these either.
		backend("plain", "Plain Agent", { link: "http://plain.example/" }),
		backend("trick", "Trick Agent", { link: "javascript:alert(1)" }),
	];
	// The row that opens the sheet; Hotline Agent's Add opens one of its own.
	const door = () => container.querySelector<HTMLButtonElement>('button.menu-row[aria-haspopup="dialog"]')!;
	const sheet = () => document.querySelector<HTMLElement>('[role="dialog"][aria-label="Other agents"]');
	const open = () => sheet() !== null && sheet()!.closest("[hidden]") === null;
	const grids = () => [...sheet()!.querySelectorAll(".wz-others-grid")].map((grid) => [...grid.querySelectorAll(".wz-other-name")].map((name) => name.textContent));
	const cellOf = (name: string) => [...sheet()!.querySelectorAll<HTMLElement>(".wz-other")].find((cell) => cell.querySelector(".wz-other-name")?.textContent === name)!;
	const keyDown = (target: Element, key: string, more: Record<string, unknown> = {}) =>
		act(async () => {
			target.dispatchEvent(new window.KeyboardEvent("keydown", { key, bubbles: true, ...more }) as unknown as Event);
		});

	test("Other agents opens a sheet over the step: every name in one grid to read, an arrow to each site, one key", async () => {
		listed = withOthers().filter((one) => one.id !== "droid");
		await toAgents();
		// The step stays behind it, as it was.
		expect(open()).toBe(false);
		expect(door().textContent).toBe("Other agentsBest effort");
		await act(async () => door().click());
		expect(open()).toBe(true);
		expect(sheet()!.getAttribute("aria-modal")).toBe("true");
		expect(document.activeElement).toBe(sheet());
		expect(heading()).toBe("You're ready to go");
		const words = sheet()!.textContent ?? "";
		expect(words).toContain("Other agents");
		expect(words).toContain("Best effort · downloaded when used");
		// Every name in one grid, in the desk's order, the ones not installed among them; no group label.
		expect(grids()).toEqual([["Amp", "Gemini CLI", "Kimi CLI", "OpenCode", "Plain Agent", "Trick Agent"]]);
		expect(sheet()!.querySelectorAll(".menu-label")).toHaveLength(0);
		expect(words).not.toContain("Install these yourself");
		// The cells are not keys: each holds exactly one, its site's arrow, when it has a site the window may open.
		expect(sheet()!.querySelectorAll(".wz-other:is(button, a, [tabindex])")).toHaveLength(0);
		const sites = (name: string) => [...cellOf(name).querySelectorAll<HTMLButtonElement>(".wz-other-site")];
		expect(sites("Amp").map((one) => [one.getAttribute("aria-label"), one.getAttribute("title")])).toEqual([["Open Amp site", "ampcode.com"]]);
		expect(sites("OpenCode").map((one) => one.getAttribute("aria-label"))).toEqual(["Open OpenCode site"]);
		for (const name of ["Kimi CLI", "Plain Agent", "Trick Agent"]) expect(sites(name)).toHaveLength(0);
		// The (i) stands beside the person's own installs alone, its words its description.
		const infos = [...sheet()!.querySelectorAll<HTMLButtonElement>(".wz-info")];
		expect(infos.map((one) => one.closest(".wz-other")?.querySelector(".wz-other-name")?.textContent)).toEqual(["Gemini CLI", "OpenCode"]);
		for (const info of infos) {
			const about = document.getElementById(info.getAttribute("aria-describedby") ?? "");
			expect(about?.textContent).toBe("Not installed. Install it yourself.");
			expect(about?.getAttribute("role")).toBe("tooltip");
		}
		expect(cellOf("Amp").querySelector(".wz-info")).toBeNull();
		// Shown while the keyboard is on it, put away after.
		const tip = () => document.getElementById(infos[0]!.getAttribute("aria-describedby") ?? "")!;
		expect(tip().hasAttribute("data-shown")).toBe(false);
		await act(async () => infos[0]!.focus());
		expect(tip().hasAttribute("data-shown")).toBe(true);
		await act(async () => infos[0]!.blur());
		expect(tip().hasAttribute("data-shown")).toBe(false);
		expect(sheet()!.querySelectorAll(".agent-row")).toHaveLength(0);
		expect(words).not.toContain("Starts on first use");
		// The arrows open each site; the docs are one quiet link; Done the one lit key.
		expect(sheet()!.querySelector(".btn-primary")?.textContent).toBe("Done");
		expect([...sheet()!.querySelectorAll(".wz-others-foot button")].map((one) => one.textContent)).toEqual(["Setup docs↗", "Done"]);
		const opened: string[] = [];
		const link = spyOn(native, "openLink").mockImplementation(async (url: string) => {
			opened.push(url);
		});
		await act(async () => sites("Amp")[0]!.click());
		await act(async () => sites("OpenCode")[0]!.click());
		await act(async () => sheet()!.querySelector<HTMLButtonElement>(".wz-others-docs")!.click());
		link.mockRestore();
		expect(opened).toEqual(["https://ampcode.com/", "https://opencode.ai/", agents.SETUP_DOCS]);

		// Done closes it, and the focus goes back to the row that opened it.
		await act(async () => sheet()!.querySelector<HTMLButtonElement>(".btn-primary")!.click());
		expect(open()).toBe(false);
		expect(sheet()!.getAttribute("aria-modal")).toBe("false");
		expect(document.activeElement).toBe(door());
		expect(primary()?.textContent).toBe("Continue");
	});

	test("Escape and a press on the scrim close it, focus back on its row; Tab goes round inside", async () => {
		listed = withOthers();
		await toAgents();
		await act(async () => door().click());
		const keys = [...sheet()!.querySelectorAll<HTMLButtonElement>("button")];
		const last = keys.at(-1)!;
		expect(last.textContent).toBe("Done");
		last.focus();
		await keyDown(last, "Tab");
		expect(document.activeElement).toBe(keys[0]!);
		await keyDown(keys[0]!, "Tab", { shiftKey: true });
		expect(document.activeElement).toBe(last);
		await keyDown(last, "Escape");
		expect(open()).toBe(false);
		expect(document.activeElement).toBe(door());

		await act(async () => door().click());
		expect(open()).toBe(true);
		// A press inside the card does not close it; one on the scrim does.
		await act(async () => {
			sheet()!.dispatchEvent(new window.MouseEvent("mousedown", { bubbles: true }) as unknown as Event);
		});
		expect(open()).toBe(true);
		const scrim = sheet()!.parentElement!;
		await act(async () => {
			scrim.dispatchEvent(new window.MouseEvent("mousedown", { bubbles: true }) as unknown as Event);
		});
		expect(open()).toBe(false);
		expect(document.activeElement).toBe(door());
	});

	test("one that wants a sign-in is a row with its key above the grid; its sign-in goes on after the sheet closes, and counts once landed", async () => {
		listed = withOthers().map((one) => (one.id === "claude-acp" || one.id === "codex-acp" ? { ...one, signIn: true } : one));
		signInPolls = [{ state: "running", output: "", method: "agent" }];
		await toAgents();
		expect(primary()?.disabled).toBe(true);
		await act(async () => door().click());
		const labels = () => [...sheet()!.querySelectorAll(".menu-label")].map((one) => one.textContent);
		expect(labels()).toEqual(["Needs setup", "Available"]);
		const droid = () => sheet()!.querySelector<HTMLElement>(".agent-row")!;
		expect(droid().querySelector(".menu-row-title")?.textContent).toBe("Factory Droid");
		expect(droid().querySelector(".menu-row-under")?.textContent).toBe("Signed out");
		expect(grids()[0]).not.toContain("Factory Droid");
		await act(async () => droid().querySelector<HTMLButtonElement>(".set-key")!.click());
		await settle();
		await settle();
		expect(core().asked("backend.auth.start")).toEqual([{ backendId: "droid", cols: expect.any(Number), rows: 24 }]);
		expect(droid().querySelector(".menu-row-under")?.textContent).toBe("Finish in your browser");

		// Closed while it runs: nothing is cancelled, and it is still running when opened again.
		await act(async () => sheet()!.querySelector<HTMLButtonElement>(".btn-primary")!.click());
		expect(open()).toBe(false);
		await wait(260);
		await settle();
		expect(core().asked("backend.auth.cancel")).toEqual([]);
		await act(async () => door().click());
		expect(droid().querySelector(".menu-row-under")?.textContent).toBe("Finish in your browser");

		// Landed: it stays where it stood, ticked, and lights Continue.
		signInPolls = [{ state: "succeeded", output: "" }];
		listed = listed.map((one) => (one.id === "droid" ? { ...one, signIn: false } : one));
		await wait(260);
		await settle();
		await settle();
		expect(droid().querySelector(".menu-row-under")?.textContent).toBe("Signed in");
		expect(droid().querySelector('[aria-label="Signed in"]')).not.toBeNull();
		expect(droid().querySelector(".set-key")).toBeNull();
		expect(labels().slice(0, 2)).toEqual(["Ready", "Available"]);
		expect(primary()?.disabled).toBe(false);
	});
});

describe("step 2, the first teammate", () => {
	test("Create makes it with the suggested name, on the first ready agent, with the first goal", async () => {
		await toAgents();
		await press("Continue");
		await settle();
		expect(heading()).toBe("Meet your first teammate");
		expect(text()).toContain("2 of 2");
		expect(document.activeElement?.textContent).toBe("Meet your first teammate");
		const name = container.querySelector<HTMLInputElement>("input#wz-name")!.value;
		expect(NAMES).toContain(name);
		// Two ready: a choice, on the first of them.
		expect(container.querySelector('.wz-circle[aria-checked="true"]')?.getAttribute("aria-label")).toBe("Claude Code");
		expect(container.querySelector('.wz-chip[aria-checked="true"]')?.textContent).toBe("Anything");
		// No face to pick: the one it gets, drawn by the desk for the seed the draft will send.
		const [preview] = formSeeds().map((seed) => ({ seed }));
		expect(preview?.seed).toMatch(/^[A-Za-z0-9_-]{1,64}$/);
		const face = container.querySelector<HTMLImageElement>(".wz-face .avatar img");
		expect(decodeURIComponent(face?.getAttribute("src") ?? "")).toBe(`data:image/svg+xml;charset=utf-8,${PREVIEW}`);
		await press("Create");
		await settle();
		await settle();
		expect(core().asked("settings.update")).toEqual([{ patch: { defaultBackendId: "claude-acp" } }]);
		expect(core().asked("persona.create")).toEqual([{ draft: { name, goal: FIRST_GOAL, backendId: "claude-acp", faceSeed: preview?.seed } }]);
		expect(created).toEqual(["p1"]);
		expect(core().asked("session.start")).toEqual([{ personaId: "p1" }]);
		expect(core().asked("avatar.generate")).toEqual([{ personaId: "p1" }]);
	});

	test("on Hotline Agent it runs at the room's model, its one circle chosen and the model said beneath", async () => {
		listed = noneReady();
		await toAgents({ models: [gpt] });
		await press("Continue");
		await settle();
		expect([...container.querySelectorAll('.wz-circle[role="radio"]')].map((one) => one.getAttribute("aria-label"))).toEqual(["Hotline Agent"]);
		expect(container.querySelector('.wz-circle[aria-checked="true"]')?.getAttribute("aria-label")).toBe("Hotline Agent");
		expect(container.querySelector(".wz-runs-name")?.textContent).toBe("Hotline Agent · GPT-5.5");
		await press("Create");
		await settle();
		const draft = (core().asked("persona.create")[0] as { draft: Record<string, unknown> }).draft;
		expect(draft["backendId"]).toBe("hotline");
		expect(draft["modelId"]).toBe("openai/gpt-5.5");
		expect(core().asked("settings.update")).toEqual([]);
	});

	test("the dice rolls another name and another face; typing keeps the face", async () => {
		await toAgents();
		await press("Continue");
		await settle();
		const field = () => container.querySelector<HTMLInputElement>("input#wz-name")!;
		const first = field().value;
		expect(formSeeds()).toHaveLength(1);
		await act(async () => container.querySelector<HTMLButtonElement>('button[aria-label="Roll name and face"]')!.click());
		await settle();
		expect(field().value).not.toBe(first);
		expect(NAMES).toContain(field().value);
		const seeds = formSeeds();
		expect(seeds).toHaveLength(2);
		expect(seeds[1]).not.toBe(seeds[0]);
		// The face held while the new one was drawn: never blank, never the initial.
		expect(container.querySelector(".wz-face .avatar img")).not.toBeNull();
		// Typing a name draws no new face.
		const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field()), "value")?.set;
		await act(async () => {
			setter?.call(field(), "Juno");
			field().dispatchEvent(new window.Event("input", { bubbles: true }));
		});
		await settle();
		expect(formSeeds()).toHaveLength(2);
		await press("Create");
		await settle();
		await settle();
		expect((core().asked("persona.create")[0] as { draft: { name: string; faceSeed: string } }).draft).toMatchObject({ name: "Juno", faceSeed: seeds[1] });
	});

	test("while the desk draws the face its place is held empty, and a desk that cannot draws the initial", async () => {
		await toAgents();
		const answer = core().send.bind(core());
		let held: (() => void) | undefined;
		core().send = (data: string) => {
			const frame = JSON.parse(data) as { id: number; cmd?: string };
			if (frame.cmd !== "avatar.preview") return answer(data);
			core().sent.push(frame);
			held = () => core().reply({ id: frame.id, ok: false, error: "Unknown command" });
		};
		await press("Continue");
		await settle();
		const place = container.querySelector<HTMLElement>(".wz-face .avatar")!;
		expect(place.textContent).toBe("");
		expect(place.querySelector("img")).toBeNull();
		expect(place.style.width).toBe("120px");
		await act(async () => held?.());
		await settle();
		const initial = container.querySelector<HTMLElement>(".wz-face .avatar")!;
		expect(initial.textContent).toBe(container.querySelector<HTMLInputElement>("input#wz-name")!.value.charAt(0).toUpperCase());
		expect(initial.style.width).toBe("120px");
	});

	test("a returning room that can already run opens on the teammate; Back is step 1 with Continue lit", async () => {
		welcome = fresh({ canRun: true, defaultBackendId: "codex-acp" });
		await show();
		expect(heading()).toBe("Meet your first teammate");
		await press("Back");
		await settle();
		expect(heading()).toBe("You're ready to go");
		expect(primary()?.disabled).toBe(false);
		await press("Back");
		expect(text()).toContain("Welcome to Hotline");
	});
});
