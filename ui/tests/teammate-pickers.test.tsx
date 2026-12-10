import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { BackendChoice, ConfigChoice } from "../src/generated/contract";
import { installDom } from "./dom";

// The new teammate form's two choices: Runs on as circles (and "…" for the
// other agents), Helps with as chips over the goal's words, and Refine.
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { TeammateForm } = await import("../src/components/TeammateForm");
const { wire } = await import("../src/wire");
const { FIRST_GOAL, GOALS } = await import("../src/goals");
const { replaceDesks, wireFor } = await import("../src/desks");

const BACKENDS: BackendChoice[] = [
	{ id: "hotline", name: "Hotline Agent", description: "" },
	{ id: "claude-acp", name: "Claude Code", description: "" },
	{ id: "codex-acp", name: "Codex", description: "" },
	{ id: "grok-build", name: "Grok Build", description: "", signIn: true },
	{ id: "antigravity-acp", name: "Google Antigravity", description: "", unavailable: "Not installed" },
	{ id: "goose", name: "Goose", description: "" },
	{ id: "droid", name: "Factory Droid", description: "", unavailable: "Not installed" },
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
let asked: { cmd: string; params: Record<string, unknown> }[];
let refined: () => Promise<{ text: string }>;
let drawn: (seed: string) => Promise<{ svg: string }>;

beforeEach(async () => {
	restores = [];
	asked = [];
	refined = async () => ({ text: "Help me plan trips and keep them in one list." });
	drawn = async () => ({ svg: SVG });
	const installed = installDom({ ResizeObserver: NoResize });
	teardown = installed.teardown;
	replaceDesks([{ id: "local", name: "This computer", kind: "local", origin: "", token: "" }]);
	const connection = wireFor("local");
	const subscription = spyOn(connection, "subscribe").mockImplementation((_target, handlers) => {
		let cancelled = false;
		queueMicrotask(() => {
			if (!cancelled) handlers.snapshot([{ kind: "setting", id: "defaultBackendId", value: "hotline" }] as never[]);
		});
		return () => {
			cancelled = true;
		};
	});
	restores.push(() => subscription.mockRestore());
	const command = spyOn(connection, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
		asked.push({ cmd, params });
		if (cmd === "backends.list") return BACKENDS;
		if (cmd === "computer.runtimes") return [];
		if (cmd === "avatar.preview") return drawn(params["seed"] as string);
		if (cmd === "goal.refine") return refined();
		if (cmd === "persona.create") return { id: "p9" };
		if (cmd === "settings.update" || cmd === "session.start" || cmd === "avatar.generate") return null;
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

async function mount(first: boolean) {
	await act(async () => {
		root.render(<TeammateForm first={first} models={[GPT]} onCreated={() => {}} />);
	});
	await settle();
	await settle();
}

const circles = () => [...container.querySelectorAll<HTMLButtonElement>('.wz-circle[role="radio"]')];
const names = () => circles().map((one) => one.getAttribute("aria-label"));
const chosen = () => container.querySelector('.wz-circle[aria-checked="true"]')?.getAttribute("aria-label");
const circle = (name: string) => circles().find((one) => one.getAttribute("aria-label") === name)!;
const chip = (words: string) => [...container.querySelectorAll<HTMLButtonElement>(".wz-chip")].find((one) => one.textContent === words)!;
const box = () => container.querySelector<HTMLTextAreaElement>("textarea.wz-goal-field");
const shown = () => container.querySelector(".wz-goal-words[data-shown]")?.textContent ?? null;
const key = (words: string) => [...container.querySelectorAll<HTMLButtonElement>(".wz-goal-key")].find((one) => one.textContent?.trim() === words);
const sheet = () => document.querySelector<HTMLElement>('[role="dialog"][aria-label="Other agents"]');
const click = async (element: HTMLElement) => {
	await act(async () => element.click());
	await settle();
};
const type = async (field: HTMLInputElement | HTMLTextAreaElement, value: string) => {
	const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value")?.set;
	await act(async () => {
		setter?.call(field, value);
		field.dispatchEvent(new window.Event("input", { bubbles: true }));
	});
};
const create = async () => {
	const name = container.querySelector<HTMLInputElement>("input#wz-name")!;
	if (name.value === "") await type(name, "Ada");
	await click([...container.querySelectorAll<HTMLButtonElement>("button")].find((one) => one.textContent?.trim() === "Create")!);
	await settle();
	return (asked.find((one) => one.cmd === "persona.create")?.params["draft"] ?? {}) as Record<string, unknown>;
};

test("the wizard's circles are the ready first-class agents, in order, then the other agents' key", async () => {
	await mount(true);
	expect(names()).toEqual(["Hotline Agent", "Claude Code", "Codex"]);
	expect(chosen()).toBe("Hotline Agent");
	const more = container.querySelector<HTMLButtonElement>('.wz-circle[aria-label="Other agents"]');
	expect(more?.getAttribute("aria-haspopup")).toBe("dialog");
	// One tab stop, on the one chosen.
	expect(circles().map((one) => one.tabIndex)).toEqual([0, -1, -1]);
	// The choice in words is on the label's line, said once as it changes.
	const said = container.querySelector(".wz-runs-head .wz-runs-name");
	expect(said?.textContent).toBe("Hotline Agent · GPT-5.5");
	expect(said?.getAttribute("aria-live")).toBe("polite");
	expect(more?.classList.contains("wz-circle-more")).toBe(true);
});

test("from the plus an agent that needs a sign-in has a dimmed circle too", async () => {
	await mount(false);
	expect(names()).toEqual(["Hotline Agent", "Claude Code", "Codex", "Grok Build"]);
	expect(circle("Grok Build").hasAttribute("data-dim")).toBe(true);
	expect(circle("Codex").hasAttribute("data-dim")).toBe(false);
});

test("choosing a circle, by a press or the arrows, sets the draft's agent", async () => {
	await mount(true);
	await click(circle("Codex"));
	expect(chosen()).toBe("Codex");
	expect(container.querySelector(".wz-runs-name")?.textContent).toBe("Codex");
	await act(async () => circle("Codex").dispatchEvent(new window.KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true })));
	await settle();
	expect(chosen()).toBe("Claude Code");
	expect(document.activeElement?.getAttribute("aria-label")).toBe("Claude Code");
	expect((await create())["backendId"]).toBe("claude-acp");
});

test("the other agents' sheet picks one, which gets a circle of its own", async () => {
	await mount(true);
	const more = container.querySelector<HTMLButtonElement>('.wz-circle[aria-label="Other agents"]')!;
	await click(more);
	expect(sheet()?.querySelector(".wz-others-lead")?.textContent).toBe("Pick one · downloaded when used");
	// One not installed is no key; one that is, is.
	const cells = [...sheet()!.querySelectorAll<HTMLButtonElement>("button.wz-pick")];
	expect(cells.map((one) => one.querySelector(".wz-other-name")?.textContent)).toEqual(["Goose"]);
	expect(sheet()!.querySelector(".wz-other[data-missing]")?.textContent).toContain("Factory Droid");
	await click(cells[0]!);
	expect(sheet()).toBeNull();
	expect(names()).toEqual(["Hotline Agent", "Claude Code", "Codex", "Goose"]);
	expect(chosen()).toBe("Goose");
	expect(document.activeElement).toBe(more);
	// It stays while the form is open, the one chosen marked in the sheet.
	await click(circle("Codex"));
	expect(names()).toContain("Goose");
	await click(circle("Goose"));
	await click(more);
	expect(sheet()!.querySelector('button.wz-pick[aria-current="true"] .wz-other-name')?.textContent).toBe("Goose");
	await click([...sheet()!.querySelectorAll<HTMLButtonElement>("button")].find((one) => one.textContent === "Cancel")!);
	expect(sheet()).toBeNull();
	expect((await create())["backendId"]).toBe("goose");
});

test("Escape closes the sheet with nothing picked, back on its key", async () => {
	await mount(true);
	const more = container.querySelector<HTMLButtonElement>('.wz-circle[aria-label="Other agents"]')!;
	await click(more);
	await act(async () => sheet()!.dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
	await settle();
	expect(sheet()).toBeNull();
	expect(document.activeElement).toBe(more);
	expect(chosen()).toBe("Hotline Agent");
});

test("a chip sets the goal and shows its words; Anything is the first goal", async () => {
	await mount(true);
	expect(shown()).toBe(FIRST_GOAL);
	const research = GOALS.find((one) => one.label === "Research")!;
	await click(chip("Research"));
	expect(chip("Research").getAttribute("aria-checked")).toBe("true");
	expect(shown()).toBe(research.goal);
	expect(box()).toBeNull();
	expect((await create())["goal"]).toBe(research.goal);
});

test("Custom starts from the words on show, and what is typed is the goal", async () => {
	await mount(false);
	await click(chip("Code"));
	await click(chip("Custom"));
	expect(box()?.value).toBe(GOALS.find((one) => one.label === "Code")!.goal);
	expect(box()?.placeholder).toBe("What it helps with");
	await type(box()!, "Keep the books.");
	expect(chip("Custom").getAttribute("aria-checked")).toBe("true");
	expect((await create())["goal"]).toBe("Keep the books.");
});

test("Refine asks the chosen agent and puts its words in the box; Undo puts them back", async () => {
	await mount(true);
	await click(circle("Codex"));
	await click(chip("Custom"));
	await type(box()!, "");
	expect(key("Refine")?.disabled).toBe(true);
	await type(box()!, "plan my trips");
	expect(key("Refine")?.disabled).toBe(false);
	await click(key("Refine")!);
	expect(asked.filter((one) => one.cmd === "goal.refine").map((one) => one.params)).toEqual([{ backendId: "codex-acp", text: "plan my trips" }]);
	expect(box()?.value).toBe("Help me plan trips and keep them in one list.");
	await click(key("Undo")!);
	expect(box()?.value).toBe("plan my trips");
	expect(key("Undo")).toBeUndefined();
	// Undo stays only until the person types.
	await click(key("Refine")!);
	expect(key("Undo")).toBeDefined();
	await type(box()!, "plan my trips, mostly flights");
	expect(key("Undo")).toBeUndefined();
	expect((await create())["goal"]).toBe("plan my trips, mostly flights");
});

test("while it refines, the box is read-only and the key says so", async () => {
	let answer: (value: { text: string }) => void = () => {};
	refined = () => new Promise((resolve) => (answer = resolve));
	await mount(true);
	await click(chip("Custom"));
	await type(box()!, "plan my trips");
	await click(key("Refine")!);
	expect(box()?.readOnly).toBe(true);
	expect(key("Refining")?.disabled).toBe(true);
	await act(async () => answer({ text: "Plan my trips." }));
	await settle();
	expect(box()?.readOnly).toBe(false);
	expect(box()?.value).toBe("Plan my trips.");
});

test("a refine that fails says so on one line and leaves the words", async () => {
	refined = async () => {
		throw new Error("Sign in to this agent first.");
	};
	await mount(true);
	await click(chip("Custom"));
	await type(box()!, "plan my trips");
	await click(key("Refine")!);
	expect(box()?.value).toBe("plan my trips");
	expect(container.querySelector(".wz-goal-said")?.textContent).toBe("Couldn't refine · Sign in to this agent first");
	expect(key("Undo")).toBeUndefined();
	await type(box()!, "plan my trips!");
	expect(container.querySelector(".wz-goal-said")?.textContent).toBe("");
});

test("the dice rolls a new name and face, holding the old face until the new one is drawn", async () => {
	await mount(false);
	const seeds = () => asked.filter((one) => one.cmd === "avatar.preview").map((one) => one.params["seed"] as string);
	const face = () => container.querySelector(".wz-face .avatar img")?.getAttribute("src");
	const name = container.querySelector<HTMLInputElement>("input#wz-name")!;
	expect(seeds()).toHaveLength(1);
	const before = face();
	expect(before).toContain("data:image/svg+xml");
	let answer: () => void = () => {};
	drawn = () => new Promise((resolve) => (answer = () => resolve({ svg: SVG.replace("#002b2d", "#3a2b00") })));
	await click(container.querySelector<HTMLButtonElement>('button[aria-label="Roll name and face"]')!);
	expect(name.value).not.toBe("");
	expect(seeds()).toHaveLength(2);
	expect(seeds()[1]).not.toBe(seeds()[0]);
	// While the desk draws, the old face stays: no blank, no initial.
	expect(face()).toBe(before);
	await act(async () => answer());
	await settle();
	expect(face()).not.toBe(before);
	// Typing changes the name only.
	await type(name, "Ada");
	await settle();
	expect(seeds()).toHaveLength(2);
	expect((await create())["faceSeed"]).toBe(seeds()[1]);
});
