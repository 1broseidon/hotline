import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { BackendChoice, ConfigChoice } from "../src/generated/contract";
import { installDom } from "./dom";

// Rendering needs the shell's platform and motion preference, not a live desk.
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { TeammateForm } = await import("../src/components/TeammateForm");
const { wire } = await import("../src/wire");
const { FIRST_GOAL } = await import("../src/goals");
const { replaceDesks, wireFor } = await import("../src/desks");

// The agents a desk offers, as the registry names them. A harness runs as its
// own process on the person's account, outside Hotline's sandbox
// (driver/acp/session.rs `spawn`), so the form must not say it is kept to its
// folder; only Hotline Agent's own tools are.
const BACKENDS: BackendChoice[] = [
	{ id: "hotline", name: "Hotline Agent", description: "" },
	{ id: "claude-acp", name: "Claude Code", description: "" },
	{ id: "codex-acp", name: "Codex", description: "" },
	{ id: "grok-build", name: "Grok Build", description: "", signIn: true },
	{ id: "antigravity-acp", name: "Google Antigravity", description: "", unavailable: "Not installed" },
];
const GPT: ConfigChoice = { id: "openai/gpt-5.5", name: "GPT-5.5", group: "ChatGPT" };
const SVG = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 4"><rect width="4" height="4" fill="#002b2d"/></svg>';

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let restores: (() => void)[];
let teardown: () => Promise<void>;
let defaultBackendId = "hotline";
let asked: { cmd: string; params: Record<string, unknown> }[];
let listed: BackendChoice[];

beforeEach(async () => {
	restores = [];
	asked = [];
	listed = BACKENDS;
	const installed = installDom({ ResizeObserver: NoResize });
	teardown = installed.teardown;
	// The folder picker, as the shell answers it.
	(installed.dom as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
		invoke: async (cmd: string) => (cmd === "plugin:dialog|open" ? "/Users/ada/notes" : null),
		transformCallback: () => 0,
	};
	replaceDesks([{ id: "local", name: "This computer", kind: "local", origin: "", token: "" }]);
	const connection = wireFor("local");
	const subscription = spyOn(connection, "subscribe").mockImplementation((_target, handlers) => {
		let cancelled = false;
		queueMicrotask(() => {
			if (!cancelled) handlers.snapshot([{ kind: "setting", id: "defaultBackendId", value: defaultBackendId }] as never[]);
		});
		return () => {
			cancelled = true;
		};
	});
	restores.push(() => subscription.mockRestore());
	const command = spyOn(connection, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
		asked.push({ cmd, params });
		if (cmd === "backends.list") return listed;
		if (cmd === "computer.runtimes") return [{ state: "ready" }];
		if (cmd === "avatar.preview") return { svg: SVG };
		if (cmd === "persona.create") return { id: "p9" };
		if (cmd === "session.start" || cmd === "avatar.generate") return null;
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

const settle = () => act(async () => new Promise((resolve) => setTimeout(resolve, 5)));

async function mount(backendId: string, models: ConfigChoice[] = []) {
	defaultBackendId = backendId;
	await act(async () => {
		root.render(<TeammateForm models={models} onCreated={() => {}} />);
	});
	await settle();
	await settle();
}

const text = () => container.textContent ?? "";
const button = (words: string) => [...container.querySelectorAll<HTMLButtonElement>("button")].find((one) => one.textContent?.trim() === words);
const press = async (words: string) => {
	const key = button(words);
	if (key === undefined) throw new Error(`No ${words}`);
	await act(async () => key.click());
	await settle();
};
const type = async (selector: string, value: string) => {
	const field = container.querySelector<HTMLInputElement | HTMLTextAreaElement>(selector);
	if (field === null) throw new Error(`No ${selector}`);
	const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value")?.set;
	await act(async () => {
		setter?.call(field, value);
		field.dispatchEvent(new window.Event("input", { bubbles: true }));
	});
};
const toggle = async (title: string) => {
	const row = [...container.querySelectorAll<HTMLLabelElement>("label.set-row")].find((one) => one.querySelector(".set-row-name")?.textContent === title);
	if (row === undefined) throw new Error(`No ${title}`);
	await act(async () => row.querySelector<HTMLInputElement>("input")!.click());
};
const runsOn = () => container.querySelector('button[aria-label="Runs on"]')?.textContent ?? "";
const choose = async (name: string) => {
	await act(async () => container.querySelector<HTMLButtonElement>('button[aria-label="Runs on"]')!.click());
	const item = [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find((one) => one.textContent?.includes(name));
	if (item === undefined) throw new Error(`${name} is not offered`);
	await act(async () => item.click());
	await settle();
};
const folderTip = () => container.querySelector('label[for="wz-cwd"]')?.getAttribute("title") ?? "";

for (const backend of BACKENDS.filter((one) => one.id !== "hotline" && one.unavailable === undefined)) {
	test(`a ${backend.name} teammate is not said to be kept to its folder`, async () => {
		await mount(backend.id);
		if (!runsOn().includes(backend.name)) await choose(backend.name);
		expect(runsOn()).toContain(backend.name);
		expect(text()).toContain("Its own permissions");
		await press("More");
		expect(folderTip()).not.toContain("only touches files here");
		expect(folderTip()).toContain(`${backend.name} runs with its own permissions`);
		expect(text()).not.toContain("Whole machine");
	});
}

test("a Hotline Agent teammate keeps its folder words", async () => {
	await mount("hotline", [GPT]);
	expect(text()).not.toContain("Its own permissions");
	await press("More");
	expect(folderTip()).toContain("only touches files here");
	expect(text()).toContain("Whole machine");
});

test("from the plus the name is the person's, the face is the desk's, and the rest waits behind More", async () => {
	await mount("hotline", [GPT]);
	expect(container.querySelector<HTMLInputElement>("input#wz-name")?.value).toBe("");
	expect(container.querySelector(".wz-face .avatar img")?.getAttribute("src")).toContain("data:image/svg+xml");
	expect(runsOn()).toBe("Hotline Agent · GPT-5.5");
	expect(container.querySelector('button[aria-label="Helps with"]')?.textContent).toContain("Anything");
	expect(container.querySelector("#wz-goal")).toBeNull();
	expect(button("More")?.getAttribute("aria-expanded")).toBe("false");
	// One lit key, and it waits for a name.
	expect(container.querySelectorAll(".btn-primary")).toHaveLength(1);
	expect(button("Create")?.disabled).toBe(true);
});

test("a ready agent is chosen over a room default that needs setting up", async () => {
	await mount("grok-build");
	expect(runsOn()).toContain("Claude Code");
	expect(container.querySelector(".wz-rows")).toBeNull();
});

test("with no agent ready, the room's default stands, its row and key under Runs on", async () => {
	listed = BACKENDS.filter((one) => one.id === "hotline" || one.signIn === true || one.unavailable !== undefined);
	await mount("hotline");
	expect(runsOn()).toContain("Hotline Agent");
	const rows = [...container.querySelectorAll(".set-pane > *")].map((one) => one.textContent ?? "");
	const under = rows.findIndex((one) => one.includes("No account connected"));
	expect(rows[under - 1]).toContain("Runs on");
	expect(rows[under + 1]).toContain("Helps with");
});

test("an agent that needs a sign-in can be chosen, and says so under Runs on with its key", async () => {
	await mount("claude-acp");
	await choose("Grok Build");
	expect(runsOn()).toContain("Grok Build");
	const row = container.querySelector(".wz-rows .agent-row");
	expect(row?.textContent).toContain("Signed out");
	expect(row?.querySelector(".set-key")?.textContent).toBe("Sign in");
	// An agent not installed is not offered.
	await act(async () => container.querySelector<HTMLButtonElement>('button[aria-label="Runs on"]')!.click());
	const offered = [...document.querySelectorAll('[role="menuitem"]')].map((one) => one.textContent);
	expect(offered.some((one) => one?.includes("Google Antigravity"))).toBe(false);
	expect(offered.some((one) => one?.includes("Grok Build"))).toBe(true);
});

test("every field the form ever asked still reaches persona.create, in the same draft shape", async () => {
	await mount("hotline", [GPT]);
	await type("input#wz-name", "Ada");
	await press("More");
	await type("textarea#wz-goal", "Keep the books.");
	await type("input#wz-cwd", "/Users/ada/books");
	await press("Add a folder");
	await settle();
	await act(async () => container.querySelector<HTMLInputElement>(".grouped input.switch")!.click());
	await toggle("Whole machine");
	await toggle("Background work");
	await toggle("Computer");
	await press("Create");
	await settle();
	const preview = asked.find((one) => one.cmd === "avatar.preview");
	const seed = preview?.params["seed"];
	expect(seed).toMatch(/^[A-Za-z0-9_-]{1,64}$/);
	const creates = asked.filter((one) => one.cmd === "persona.create").map((one) => one.params);
	expect(creates).toEqual([
		{
			draft: {
				name: "Ada",
				goal: "Keep the books.",
				cwd: "/Users/ada/books",
				backendId: "hotline",
				modelId: "openai/gpt-5.5",
				reach: "machine",
				backgroundWork: true,
				computer: { enabled: true },
				folders: [{ path: "/Users/ada/notes", writable: true }],
				faceSeed: seed,
			},
		},
	]);
	expect(asked.filter((one) => one.cmd === "avatar.generate").map((one) => one.params)).toEqual([{ personaId: "p9" }]);
	expect(asked.filter((one) => one.cmd === "session.start").map((one) => one.params)).toEqual([{ personaId: "p9" }]);
});

test("with Picture off it keeps its initial: no face seed, nothing drawn", async () => {
	await mount("claude-acp");
	await type("input#wz-name", "Bea");
	await press("More");
	await toggle("Picture");
	expect(text()).toContain("Its initial");
	expect(container.querySelector(".wz-face .avatar")?.textContent).toBe("B");
	await press("Create");
	await settle();
	expect(asked.filter((one) => one.cmd === "persona.create").map((one) => one.params)).toEqual([{ draft: { name: "Bea", goal: FIRST_GOAL, backendId: "claude-acp" } }]);
	expect(asked.some((one) => one.cmd === "avatar.generate")).toBe(false);
});
