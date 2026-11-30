import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import type { Root } from "react-dom/client";
import type { Persona, RosterEntry, SessionInfo, SessionState } from "../src/generated/contract";
import { installDom } from "./dom";

// The conversation's header as the phone draws it (owner, 2026-11-29): a pill
// centred over the conversation with the teammate's face and name and, under
// it, only what the person must not miss; the count key at the right, a back
// key at the left in a thread, all floating over the conversation in the
// phone's shape, the same on every platform.

Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }) } });
const { conversationLine, NamePill } = await import("../src/components/NamePill");
const { standingOf } = await import("../src/components/thread/Pane");

const persona: Persona = {
	id: "pill-goldie", name: "Goldie", goal: "", backendId: "hotline", cwd: "/work",
	mcpPolicy: { mode: "none", serverIds: [] }, skillPolicy: { mode: "none", names: [] },
	backgroundWork: false, allowedSenders: [], sessionCheckpoints: [], createdAt: 1, updatedAt: 1,
};
const session = (state: SessionState): SessionInfo => ({
	personaId: persona.id, state, contextRestored: false, models: [], modes: [], configs: [], slashCommands: [],
	capabilities: { activeInput: false, loadSession: false, resume: false, fork: false, mcpHttp: false, image: false, additionalDirectories: false },
});
const entry = (state: SessionState = "ready"): RosterEntry => ({ persona, session: session(state), waiting: false, drawing: false });

describe("what the pill says under the name", () => {
	test("nothing while all is well: at rest, working, or stopped (a session is plumbing the window never reports)", () => {
		for (const state of ["idle", "ready", "thinking", "stopped"] as const) expect(conversationLine("open", entry(state))).toBeNull();
	});

	test("the wire when it is not up, then a teammate starting or failed, as the rail's vital says it", () => {
		expect(conversationLine("connecting", entry())).toEqual({ text: "Connecting…" });
		expect(conversationLine("closed", entry("thinking"))).toEqual({ text: "Reconnecting…" });
		expect(conversationLine("open", entry("starting"))).toEqual({ text: "Starting…" });
		expect(conversationLine("open", entry("error"))).toEqual({ text: "Error", tone: "danger" });
	});

	test("a thread's standing in a word, under its title", () => {
		expect(["live", "closed", "parked", "working", "running", "earlier"].map(standingOf)).toEqual(["Open", "Ended", "Parked", "Working", "Running", "Earlier"]);
	});
});

describe("the pill", () => {
	let act: typeof import("react").act;
	let root: Root;
	let container: HTMLDivElement;
	let teardown: () => Promise<void>;
	beforeEach(async () => {
		({ teardown } = installDom());
		act = (await import("react")).act;
		const { createRoot } = await import("react-dom/client");
		container = document.createElement("div");
		document.body.append(container);
		root = createRoot(container);
	});
	afterEach(async () => {
		await act(async () => root.unmount());
		await teardown();
	});

	test("is a key with the face, the name and the line, named for a reader, its tooltip what a press does", async () => {
		const pressed: number[] = [];
		await act(async () => root.render(<NamePill entry={entry("thinking")} title="Goldie" line={{ text: "Starting…" }} hint="Settings" onPress={() => pressed.push(1)} />));
		const pill = container.querySelector<HTMLButtonElement>("button.name-pill")!;
		expect(pill.querySelector(".avatar")).not.toBeNull();
		expect(pill.querySelector(".name-pill-title")?.textContent).toBe("Goldie");
		expect(pill.querySelector(".name-pill-line")?.textContent).toBe("Starting…");
		expect(pill.getAttribute("aria-label")).toBe("Goldie, working, Starting…");
		expect(pill.title).toBe("Settings");
		await act(async () => pill.click());
		expect(pressed).toEqual([1]);
		// All well: the name alone, no empty line under it.
		await act(async () => root.render(<NamePill entry={entry()} title="Goldie" line={null} hint="Settings" onPress={() => {}} />));
		expect(container.querySelector(".name-pill-line")).toBeNull();
		expect(container.querySelector("button.name-pill")?.getAttribute("aria-label")).toBe("Goldie");
	});

	test("says what waits on the person in amber and a failure in red", async () => {
		await act(async () => root.render(<NamePill entry={entry()} title="Goldie" line={{ text: "Error", tone: "danger" }} hint="Settings" onPress={() => {}} />));
		expect(container.querySelector(".name-pill-line")?.getAttribute("data-tone")).toBe("danger");
	});

	test("in a thread it is a crumb: the teammate a key back to the conversation, the thread's title and standing words on one line", async () => {
		const { ThreadCrumb } = await import("../src/components/NamePill");
		const backs: number[] = [];
		await act(async () => root.render(<ThreadCrumb entry={entry()} title="Reschedule the dentist" standing={{ text: "Needs you", tone: "needs" }} onBack={() => backs.push(1)} />));
		const crumb = container.querySelector<HTMLElement>(".name-pill.name-crumb")!;
		expect(crumb.tagName).toBe("DIV");
		const back = crumb.querySelector<HTMLButtonElement>("button.name-crumb-back")!;
		expect(back.getAttribute("aria-label")).toBe("Back to conversation");
		expect(back.title).toBe("Back to conversation");
		expect(back.querySelector(".avatar")).not.toBeNull();
		expect(crumb.querySelectorAll("button")).toHaveLength(1);
		expect(crumb.querySelector(".name-crumb-title")?.textContent).toBe("Reschedule the dentist");
		expect(crumb.querySelector(".name-crumb-standing")?.getAttribute("data-tone")).toBe("needs");
		await act(async () => back.click());
		expect(backs).toEqual([1]);
	});
});

describe("the pill's model half (trial, 2026-11-30)", () => {
	let act: typeof import("react").act;
	let root: Root;
	let container: HTMLDivElement;
	let teardown: () => Promise<void>;
	beforeEach(async () => {
		({ teardown } = installDom());
		act = (await import("react")).act;
		const { createRoot } = await import("react-dom/client");
		container = document.createElement("div");
		document.body.append(container);
		root = createRoot(container);
	});
	afterEach(async () => {
		await act(async () => root.unmount());
		await teardown();
	});
	const model = { mark: "anthropic", line: "Opus 4.8 · High" };

	test("has two keys: the name half opens Settings, the model half the Model page, each with its own tooltip", async () => {
		const pressed: string[] = [];
		await act(async () =>
			root.render(<NamePill entry={entry()} title="Goldie" line={null} hint="Settings" onPress={() => pressed.push("settings")} model={model} onModel={() => pressed.push("model")} />),
		);
		const pill = container.querySelector<HTMLElement>(".name-pill.name-pill-split")!;
		// The pill itself is words between its keys: it drags the window.
		expect(pill.tagName).toBe("DIV");
		const keys = [...pill.querySelectorAll<HTMLButtonElement>("button")];
		expect(keys.map((key) => key.className)).toEqual(["name-pill-who", "name-pill-model"]);
		const [who, half] = keys as [HTMLButtonElement, HTMLButtonElement];
		expect(who.title).toBe("Settings");
		expect(who.getAttribute("aria-label")).toBe("Goldie");
		expect(half.title).toBe("Model");
		expect(half.getAttribute("aria-label")).toBe("Model, Opus 4.8 · High");
		expect(half.querySelector(".mark")).not.toBeNull();
		expect(half.querySelector(".name-pill-model-words")?.textContent).toBe("Opus 4.8 · High");
		await act(async () => who.click());
		await act(async () => half.click());
		await act(async () => who.click());
		expect(pressed).toEqual(["settings", "model", "settings"]);
	});

	test("the status word stands after the name, before the model", async () => {
		await act(async () =>
			root.render(<NamePill entry={entry()} title="Goldie" line={{ text: "Error", tone: "danger" }} hint="Settings" onPress={() => {}} model={model} onModel={() => {}} />),
		);
		const words = [...container.querySelectorAll(".name-pill-title, .name-pill-line, .name-pill-model-words")].map((one) => one.textContent);
		expect(words).toEqual(["Goldie", "Error", "Opus 4.8 · High"]);
		expect(container.querySelector(".name-pill-who")?.getAttribute("aria-label")).toBe("Goldie, Error");
	});

	test("short of room it drops the model's words first, keeping the mark, and puts them back when the room returns", async () => {
		const { fitPill } = await import("../src/components/NamePill");
		await act(async () => root.render(<NamePill entry={entry()} title="Goldie" line={null} hint="Settings" onPress={() => {}} model={model} onModel={() => {}} />));
		const pill = container.querySelector<HTMLElement>(".name-pill-split")!;
		// The room the band gives the pill, and what each part needs: the words show only while the whole fits.
		let room = 300;
		const need = { pill: 220, words: 100, title: 50 };
		const shown = () => !pill.hasAttribute("data-drop");
		const sized = (element: Element, wants: () => number, has: () => number) => {
			Object.defineProperty(element, "scrollWidth", { configurable: true, get: wants });
			Object.defineProperty(element, "clientWidth", { configurable: true, get: has });
		};
		sized(pill, () => (shown() ? need.pill : need.pill - need.words), () => Math.min(room, shown() ? need.pill : need.pill - need.words));
		sized(pill.querySelector(".name-pill-model-words")!, () => need.words, () => need.words);
		sized(pill.querySelector(".name-pill-title")!, () => need.title, () => need.title);
		fitPill(pill);
		expect(shown()).toBe(true);
		// The menu opens beside the conversation: no room for the words.
		room = 180;
		fitPill(pill);
		expect(pill.hasAttribute("data-drop")).toBe(true);
		expect(pill.querySelector(".name-pill-model .mark")).not.toBeNull();
		// Narrower still, the words stay out (the name shortens in CSS).
		room = 90;
		fitPill(pill);
		expect(pill.hasAttribute("data-drop")).toBe(true);
		// The room comes back: the words with it.
		room = 400;
		fitPill(pill);
		expect(shown()).toBe(true);
		// And the CSS drops only the words, the mark kept, and gives the model half way before the name.
		const css = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
		expect(css).toMatch(/\.name-pill-split\[data-drop\] \.name-pill-model-words,\n\t\.name-pill-split\[data-drop\] \.name-pill-model:not\(:has\(\.mark\)\) \{\n\t\tdisplay: none;/);
		expect(css).toMatch(/\.name-pill-model \{[^}]*flex-shrink: 1000;/);
	});

	test("in a thread's crumb only the agent's mark follows the name, no model words", async () => {
		const { ThreadCrumb } = await import("../src/components/NamePill");
		await act(async () => root.render(<ThreadCrumb entry={entry()} title="Reschedule the dentist" standing={null} onBack={() => {}} mark="anthropic" />));
		const back = container.querySelector<HTMLButtonElement>("button.name-crumb-back")!;
		expect(back.querySelector(".name-crumb-name + .mark")).not.toBeNull();
		expect(container.querySelector(".name-pill-model-words")).toBeNull();
		expect(container.textContent).not.toContain("Opus");
		// No mark known, none drawn.
		await act(async () => root.render(<ThreadCrumb entry={entry()} title="Reschedule the dentist" standing={null} onBack={() => {}} mark={null} />));
		expect(container.querySelector(".mark")).toBeNull();
	});
});

describe("the floating band", () => {
	const css = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
	const rule = (selector: string) => css.match(new RegExp(`\\n\\t${selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} \\{([^}]*)\\}`))?.[1] ?? "";

	test("centres the pill between two sides that keep the same room, the window's own controls' included, so it shortens before it reaches a key", () => {
		const row = rule(".band-float .band-row");
		expect(row).toContain("grid-template-columns: minmax(min-content, 1fr) minmax(0, max-content) minmax(min-content, 1fr);");
		// Each side keeps the same room at least, and its keys' when they need more: the pill shortens before it reaches them.
		expect(rule(".band-float .band-row > .band-zone:not(.band-zone-pill)")).toContain("min-width: var(--side);");
		expect(row).toContain("--side: calc(max(var(--lead-room, 0px), var(--controls-room, 0px)) + 44px);");
		expect(css).toMatch(/\.name-pill-title,\n\t\.name-pill-line \{[^}]*text-overflow: ellipsis;/);
	});

	test("its sides start clear of the window's own controls: the back key never under the traffic lights", () => {
		expect(rule(".band-zone-left")).toContain("padding-left: var(--lead-room, 0px);");
		expect(rule(".band-zone-right")).toContain("padding-right: var(--controls-room, 0px);");
	});

	test("drags the window by its empty room, and only its keys take a press", () => {
		expect(rule(".band .band-row > .band-zone")).toContain("pointer-events: none;");
		expect(rule(".band-zone > :not(.sr-only)")).toContain("pointer-events: auto;");
	});

	test("the pill is the band's one solid raised shape, opaque on every platform, at the window's top line's scale", () => {
		const lifted = rule(".lifted");
		expect(lifted).toContain("background: var(--raised);");
		expect(lifted).not.toContain("backdrop-filter");
		// One calm strip (owner, 2026-11-30): the band is the window's 40px top line, the pill and the menu's key the height of its keys.
		expect(rule(".band-float")).toContain("height: 40px;");
		expect(rule(".name-pill")).toContain("height: 28px;");
		expect(rule(".name-pill")).toContain("border-radius: 14px;");
		expect(rule(".menu-key")).toContain("height: 28px;");
		expect(rule(".menu-key-host > .menu-key")).toContain("top: 6px;");
	});

	test("lets the conversation run under it to the window's top", () => {
		expect(rule(".float-head")).toContain("position: absolute;");
		expect(css).toMatch(/\n\.conversation:not\(:has\(\.call-head\)\) \.tape-column \{\n\tpadding-top: 64px;\n\}/);
		// What scrolls fades out under the band, solid under its line and gone 24px below it.
		expect(css).toMatch(/\n\.conversation:not\(:has\(\.call-head\)\) \.scroller::before \{[^}]*background: linear-gradient\(to bottom, var\(--canvas\) 0, var\(--canvas\) 40px, transparent\);/);
	});
});
