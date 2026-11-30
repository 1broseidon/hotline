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

describe("the pill that grows to say the model, and the agent's badge (owner's pick, 2026-11-30: A and D)", () => {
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
		document.documentElement.dataset["input"] = "pointer";
	});
	afterEach(async () => {
		await act(async () => root.unmount());
		await teardown();
	});
	const model = { mark: "anthropic", line: "Opus 4.8 · High" };
	const wait = (ms: number) => act(async () => void (await new Promise((resolve) => setTimeout(resolve, ms))));
	const pill = () => container.querySelector<HTMLElement>(".name-pill.name-pill-split")!;
	const grown = () => pill().hasAttribute("data-open");
	// React hears the pointer arrive and leave by its over and out.
	const enter = () => act(async () => void pill().dispatchEvent(new window.PointerEvent("pointerover", { bubbles: true, relatedTarget: document.body })));
	const leave = () => act(async () => void pill().dispatchEvent(new window.PointerEvent("pointerout", { bubbles: true, relatedTarget: document.body })));
	async function draw(pressed: string[] = []) {
		const { GROW_AFTER, SHRINK_AFTER } = await import("../src/components/NamePill");
		await act(async () =>
			root.render(
				<NamePill
					entry={entry()}
					title="Goldie"
					line={null}
					hint="Settings"
					onPress={() => pressed.push("settings")}
					badge={<span className="face-badge" title="Claude Code" />}
					model={model}
					onModel={() => pressed.push("model")}
				/>,
			),
		);
		return { GROW_AFTER, SHRINK_AFTER };
	}

	test("rests as the face and the name, the face wearing the agent's badge, and the model's half out of reach", async () => {
		await draw();
		expect(grown()).toBe(false);
		// The pill itself is words between its keys.
		expect(pill().tagName).toBe("DIV");
		expect(pill().querySelector(".name-pill-face .face-badge")?.getAttribute("title")).toBe("Claude Code");
		const half = pill().querySelector<HTMLButtonElement>(".name-pill-more > button.name-pill-model")!;
		expect(half.tabIndex).toBe(-1);
		const css = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
		expect(css).toMatch(/\.name-pill-split:not\(\[data-open\]\) \.name-pill-more \{\n\t\tvisibility: hidden;/);
	});

	test("grows a moment after the pointer arrives and shrinks a moment after it leaves", async () => {
		const { GROW_AFTER, SHRINK_AFTER } = await draw();
		await enter();
		expect(grown()).toBe(false);
		await wait(GROW_AFTER + 20);
		expect(grown()).toBe(true);
		expect(pill().querySelector<HTMLButtonElement>("button.name-pill-model")!.tabIndex).toBe(0);
		await leave();
		expect(grown()).toBe(true);
		await wait(SHRINK_AFTER + 20);
		expect(grown()).toBe(false);
		// Passing over it does not make it flash.
		await enter();
		await leave();
		await wait(GROW_AFTER + SHRINK_AFTER + 20);
		expect(grown()).toBe(false);
	});

	test("the keyboard in it keeps it grown, through both keys, until focus leaves it", async () => {
		await draw();
		const outside = document.createElement("button");
		document.body.append(outside);
		document.documentElement.dataset["input"] = "keys";
		const who = pill().querySelector<HTMLButtonElement>("button.name-pill-who")!;
		const half = pill().querySelector<HTMLButtonElement>("button.name-pill-model")!;
		await act(async () => who.focus());
		expect(grown()).toBe(true);
		await act(async () => half.focus());
		expect(grown()).toBe(true);
		await act(async () => outside.focus());
		expect(grown()).toBe(false);
		outside.remove();
	});

	test("a click does not keep it grown: the focus a pointer leaves is not the keyboard's", async () => {
		const pressed: string[] = [];
		const { SHRINK_AFTER } = await draw(pressed);
		const who = pill().querySelector<HTMLButtonElement>("button.name-pill-who")!;
		await act(async () => {
			who.focus();
			who.click();
		});
		expect(grown()).toBe(false);
		expect(pressed).toEqual(["settings"]);
		// Pressed while grown under the pointer, it shrinks once the pointer leaves.
		await enter();
		await wait(80);
		await act(async () => pill().querySelector<HTMLButtonElement>("button.name-pill-model")!.click());
		await leave();
		await wait(SHRINK_AFTER + 20);
		expect(grown()).toBe(false);
		expect(pressed).toEqual(["settings", "model"]);
	});

	test("its two halves are two keys: the name opens Settings, the model the Model page, each with its own tooltip", async () => {
		const pressed: string[] = [];
		await draw(pressed);
		const keys = [...pill().querySelectorAll<HTMLButtonElement>("button")];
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
		expect(pressed).toEqual(["settings", "model"]);
	});

	test("grows to the right where the band has room, else moves left by only what it lacks", async () => {
		const { growRoom } = await import("../src/components/NamePill");
		// A band: its left side's room ends at 100, its right side's at 500 (past it, the menu's key); the pill rests at 250–350.
		const row = document.createElement("div");
		row.className = "band-row";
		const left = Object.assign(document.createElement("div"), { className: "band-zone band-zone-left" });
		const right = Object.assign(document.createElement("div"), { className: "band-zone band-zone-right" });
		const box = (element: Element, from: number, to: number) => {
			element.getBoundingClientRect = () => ({ left: from, right: to, top: 0, bottom: 40, width: to - from, height: 40, x: from, y: 0, toJSON: () => ({}) });
		};
		box(left, 100, 240);
		box(right, 360, 500);
		const zone = document.createElement("div");
		row.append(left, zone, right);
		document.body.append(row);
		zone.append(container);
		await draw();
		box(pill(), 250, 350);
		expect(growRoom(pill(), 120, 0)).toEqual({ more: 120, shift: 0 });
		expect(growRoom(pill(), 180, 0)).toEqual({ more: 180, shift: 30 });
		// Already moved, it is measured from where it rests.
		box(pill(), 220, 320);
		expect(growRoom(pill(), 180, 30)).toEqual({ more: 180, shift: 30 });
		// No room either way: as far as the keys, its words shortened.
		box(pill(), 110, 490);
		expect(growRoom(pill(), 180, 0)).toEqual({ more: 20, shift: 10 });
	});

	test("in a thread's crumb the face wears the badge, and the crumb does not grow", async () => {
		const { ThreadCrumb } = await import("../src/components/NamePill");
		await act(async () => root.render(<ThreadCrumb entry={entry()} title="Reschedule the dentist" standing={null} onBack={() => {}} badge={<span className="face-badge" />} />));
		const back = container.querySelector<HTMLButtonElement>("button.name-crumb-back")!;
		expect(back.querySelector(".name-pill-face .face-badge")).not.toBeNull();
		expect(container.querySelector(".name-pill-more, .name-pill-model")).toBeNull();
	});
});

describe("the agent's badge", () => {
	test("is the agent's mark, or for Hotline Agent the model's maker's, and none for an agent with no mark", async () => {
		const { agentMark } = await import("../src/ui/Mark");
		expect(agentMark("claude-acp", "sonnet")).toBe("anthropic");
		expect(agentMark("codex-acp", "gpt-5")).toBe("openai");
		expect(agentMark("antigravity-acp", "gemini-4-neon")).toBe("google");
		expect(agentMark("hotline", "anthropic#work/claude-opus")).toBe("anthropic");
		expect(agentMark("some-new-agent", "x")).toBeNull();
	});

	test("sits on the face's bottom-right corner, clear of the lead's star, and a state dot under it takes the free top-left", () => {
		const css = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
		const rule = (selector: string) => css.match(new RegExp(`\\n\\t${selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} \\{([^}]*)\\}`))?.[1] ?? "";
		expect(rule(".face-badge")).toContain("right: -4px;");
		expect(rule(".face-badge")).toContain("bottom: -4px;");
		expect(rule(".rail-face-lead")).toContain("left: -2px;");
		expect(css).toMatch(/\.face-badge ~ \.rail-face-vital,\n\t\.face-badge ~ \.name-pill-beat \{[^}]*left: -1px;/);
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
