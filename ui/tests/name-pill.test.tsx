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

describe("the pill that grows as the phone's island to say the model (owner, 2026-11-30)", () => {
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
	const model = { mark: "anthropic", line: "Claude Opus 5.5 · High" };
	const css = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
	// Every block standing for the selector alone (not one it shares with another).
	const rule = (selector: string) =>
		[...css.matchAll(new RegExp(`\\n\\t${selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} \\{([^}]*)\\}`, "g"))]
			.filter((found) => css[(found.index ?? 0) - 1] !== ",")
			.map((found) => found[1])
			.join("");
	const wait = (ms: number) => act(async () => void (await new Promise((resolve) => setTimeout(resolve, ms))));
	const pill = () => container.querySelector<HTMLElement>(".name-pill.name-pill-split")!;
	const grown = () => pill().hasAttribute("data-open");
	// React hears the pointer arrive and leave by its over and out.
	const enter = () => act(async () => void pill().dispatchEvent(new window.PointerEvent("pointerover", { bubbles: true, relatedTarget: document.body })));
	const leave = () => act(async () => void pill().dispatchEvent(new window.PointerEvent("pointerout", { bubbles: true, relatedTarget: document.body })));
	async function draw(pressed: string[] = []) {
		const { GROW_AFTER, SHRINK_AFTER } = await import("../src/components/NamePill");
		await act(async () =>
			root.render(<NamePill entry={entry()} title="Quill" line={null} hint="Settings" onPress={() => pressed.push("settings")} model={model} onModel={() => pressed.push("model")} />),
		);
		return { GROW_AFTER, SHRINK_AFTER };
	}

	test("rests as the face and the name alone, its second line out of sight and out of reach", async () => {
		await draw();
		expect(grown()).toBe(false);
		expect(pill().tagName).toBe("DIV");
		expect(pill().querySelector(".name-pill-who .name-pill-title")?.textContent).toBe("Quill");
		expect(pill().querySelector<HTMLButtonElement>("button.name-pill-model")!.tabIndex).toBe(-1);
		expect(rule(".name-pill-model")).toContain("visibility: hidden;");
		// No badge on any face: the faces are the teammates' own.
		expect(container.querySelector(".face-badge")).toBeNull();
		expect(css).not.toContain(".face-badge");
	});

	test("grown, it is two lines: the face and the name where they rested, and under them, centred, the mark and the model", async () => {
		await draw();
		const [first, second] = [...pill().children] as [HTMLElement, HTMLElement];
		expect(first.className).toBe("name-pill-who");
		expect(second.className).toBe("name-pill-model");
		expect(second.querySelector(".mark")).not.toBeNull();
		expect(second.querySelector(".name-pill-model-words")?.textContent).toBe("Claude Opus 5.5 · High");
		// The second line lies under the first, centred, out of the band's flow.
		const line = rule(".name-pill-model");
		for (const said of ["position: absolute;", "top: 28px;", "left: 50%;", "transform: translateX(-50%);", "max-width: var(--line-room, none);"]) expect(line).toContain(said);
		// The shape grows the same either side and down; the pill's own box does not change, so the first line stays put.
		const open = rule(".name-pill-split[data-open]::before");
		expect(open).toContain("right: calc(-1 * var(--grow));");
		expect(open).toContain("left: calc(-1 * var(--grow));");
		expect(open).toContain("bottom: -26px;");
		expect(rule(".name-pill-split[data-open]")).toBe("\n\t\ttransform: translateX(var(--shift, 0px));\n\t");
		expect(rule(".name-pill-split::before")).toMatch(/transition:\n\t\t\tleft var\(--island-time\)[^;]*right var\(--island-time\)[^;]*bottom var\(--island-time\)/);
		expect(rule(".name-pill-split")).toContain("--island-time: 200ms;");
		// Reduced motion: nothing grows, the second line is simply there.
		expect(css).toMatch(/@media \(prefers-reduced-motion: reduce\) \{\n\t\t\.name-pill-split,\n\t\t\.name-pill-split::before,[^}]*transition: none;/);
	});

	test("is a capsule at every size: its round ends half its height across, at rest (28px, 14px round) and grown (54px, 27px round), as it grows too", async () => {
		const { ISLAND_HEIGHT } = await import("../src/components/NamePill");
		const shape = rule(".name-pill-split::before");
		// A radius past half the height is drawn as half the height: round ends at any height the shape passes through.
		expect(shape).toContain("border-radius: 999px;");
		expect(rule(".name-pill-split[data-open]::before")).not.toContain("border-radius");
		expect(rule(".name-pill")).toContain("height: 28px;");
		expect(ISLAND_HEIGHT).toBe(28 + 26);
		// Never narrower than tall, so the ends stay half the height: a short name and a short model still grow to a capsule.
		document.documentElement.dataset["input"] = "keys";
		await act(async () =>
			root.render(<NamePill entry={entry()} title="Al" line={null} hint="Settings" onPress={() => {}} model={{ mark: null, line: "M" }} onModel={() => {}} />),
		);
		pill().getBoundingClientRect = () => ({ left: 300, right: 340, top: 6, bottom: 34, width: 40, height: 28, x: 300, y: 6, toJSON: () => ({}) });
		pill().querySelector<HTMLElement>(".name-pill-model-measure")!.getBoundingClientRect = () => ({ left: 0, right: 30, top: 0, bottom: 24, width: 30, height: 24, x: 0, y: 0, toJSON: () => ({}) });
		await act(async () => pill().querySelector<HTMLButtonElement>("button.name-pill-who")!.focus());
		const width = 40 + 2 * Number.parseFloat(pill().style.getPropertyValue("--grow"));
		expect(width).toBeGreaterThanOrEqual(ISLAND_HEIGHT);
	});

	test("one surface: the lines have no chip of their own, the one under the pointer or the keyboard says so in its ink, and the keyboard's place has a brighter edge", () => {
		for (const line of [".name-pill-who", ".name-pill-model"]) {
			expect(css).not.toMatch(new RegExp(`\\${line}:hover[^{]*\\{[^}]*background`));
		}
		expect(css).not.toMatch(/\.name-pill-who, \.name-pill-model,? [^{]*:focus-visible \{\n\t\tbackground-color/);
		expect(rule(".name-pill-split[data-open] .name-pill-who")).toContain("color: var(--ink-2);");
		expect(css).toMatch(/\.name-pill-split\[data-open\] \.name-pill-who:hover,\n\t:root:not\(\[data-input="pointer"\]\) \.name-pill-split\[data-open\] \.name-pill-who:focus-visible \{\n\t\tcolor: var\(--ink\);/);
		expect(rule(".name-pill-model")).toContain("color: var(--ink-3);");
		expect(css).toMatch(/\.name-pill-model:hover,\n\t:root:not\(\[data-input="pointer"\]\) \.name-pill-model:focus-visible \{\n\t\tcolor: var\(--ink\);/);
		expect(css).toMatch(/:root:not\(\[data-input="pointer"\]\) \.name-pill-who:focus-visible,\n\t:root:not\(\[data-input="pointer"\]\) \.name-pill-model:focus-visible \{\n\t\tbox-shadow: inset 0 0 0 var\(--hairline\) var\(--ink-3\);/);
		// At rest, the name in the full ink as ever.
		expect(rule(".name-pill-who")).toContain("color: var(--ink);");
	});

	test("opens on purpose: the pointer rests on it 350ms first, so passing over the top line does not open it", async () => {
		const { GROW_AFTER, SHRINK_AFTER } = await draw();
		expect(GROW_AFTER).toBe(350);
		expect(SHRINK_AFTER).toBe(150);
		await enter();
		await wait(300);
		expect(grown()).toBe(false);
		await leave();
		await wait(GROW_AFTER + 50);
		expect(grown()).toBe(false);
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

	test("the keyboard in it keeps it grown, through both lines, until focus leaves it", async () => {
		await draw();
		const outside = document.createElement("button");
		document.body.append(outside);
		document.documentElement.dataset["input"] = "keys";
		const who = pill().querySelector<HTMLButtonElement>("button.name-pill-who")!;
		const second = pill().querySelector<HTMLButtonElement>("button.name-pill-model")!;
		await act(async () => who.focus());
		expect(grown()).toBe(true);
		await act(async () => second.focus());
		expect(grown()).toBe(true);
		await act(async () => outside.focus());
		expect(grown()).toBe(false);
		outside.remove();
	});

	test("a click does not keep it grown: the focus a pointer leaves is not the keyboard's", async () => {
		const pressed: string[] = [];
		const { GROW_AFTER, SHRINK_AFTER } = await draw(pressed);
		const who = pill().querySelector<HTMLButtonElement>("button.name-pill-who")!;
		await act(async () => {
			who.focus();
			who.click();
		});
		expect(grown()).toBe(false);
		expect(pressed).toEqual(["settings"]);
		// Pressed while grown under the pointer, it shrinks once the pointer leaves.
		await enter();
		await wait(GROW_AFTER + 30);
		expect(grown()).toBe(true);
		await act(async () => pill().querySelector<HTMLButtonElement>("button.name-pill-model")!.click());
		await leave();
		await wait(SHRINK_AFTER + 20);
		expect(grown()).toBe(false);
		expect(pressed).toEqual(["settings", "model"]);
	});

	test("its two lines are two keys: the name opens Settings, the model the Model page, each with its own tooltip", async () => {
		const pressed: string[] = [];
		await draw(pressed);
		const [who, second] = [...pill().querySelectorAll<HTMLButtonElement>("button")] as [HTMLButtonElement, HTMLButtonElement];
		expect(who.title).toBe("Settings");
		expect(who.getAttribute("aria-label")).toBe("Quill");
		expect(second.title).toBe("Model");
		expect(second.getAttribute("aria-label")).toBe("Model, Claude Opus 5.5 · High");
		await act(async () => who.click());
		await act(async () => second.click());
		expect(pressed).toEqual(["settings", "model"]);
	});

	test("grows evenly either side where the band has room, else moves over by only what one side lacks, and past the whole room takes all of it", async () => {
		const { growRoom } = await import("../src/components/NamePill");
		// A band: its left side's room starts at 100, its right side's ends at 500 (past it, the menu's key).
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
		// At rest 260–340, centred at 300.
		box(pill(), 260, 340);
		// Room either side: it grows 50 each way and does not move, the first line within a pixel of where it was.
		expect(growRoom(pill(), 180, 0)).toEqual({ grow: 50, shift: 0, width: 180 });
		// A second line no wider than the pill: it does not grow sideways at all.
		expect(growRoom(pill(), 60, 0)).toEqual({ grow: 0, shift: 0, width: 80 });
		// Resting nearer the right: it moves left by just what the right lacks.
		box(pill(), 380, 460);
		expect(growRoom(pill(), 180, 0)).toEqual({ grow: 50, shift: -10, width: 180 });
		// Already moved, it is measured from where it rests.
		box(pill(), 370, 450);
		expect(growRoom(pill(), 180, -10)).toEqual({ grow: 50, shift: -10, width: 180 });
		// Nearer the left: right by what the left lacks.
		box(pill(), 110, 190);
		expect(growRoom(pill(), 180, 0)).toEqual({ grow: 50, shift: 40, width: 180 });
		// Wider than the whole room: all of it, centred there, its second line shortened to fit.
		box(pill(), 260, 340);
		expect(growRoom(pill(), 600, 0)).toEqual({ grow: 160, shift: 0, width: 400 });
		row.remove();
	});

	test("follows the second line's own width: words that arrive after it is drawn widen it, and so does a mark or face that lands late", async () => {
		// The band's room is wide; line 2's copy is as wide as its words and its mark say, the way the window lays it out.
		let markWidth = 0;
		const copyWidth = (copy: Element) => markWidth + (copy.textContent?.length ?? 0) * 7;
		const resized: Array<() => void> = [];
		const Observer = class {
			constructor(private readonly heard: () => void) {}
			observe() {
				resized.push(this.heard);
			}
			disconnect() {}
		};
		Object.assign(globalThis, { ResizeObserver: Observer });
		Object.assign(window, { ResizeObserver: Observer });
		const draw = (line: string) =>
			act(async () => root.render(<NamePill entry={entry()} title="Quill" line={null} hint="Settings" onPress={() => {}} model={{ mark: "anthropic", line }} onModel={() => {}} />));
		await draw("Opus 5.5");
		const copy = () => pill().querySelector<HTMLElement>(".name-pill-model-measure")!;
		const sized = () => {
			copy().getBoundingClientRect = () => ({ left: 0, right: copyWidth(copy()), top: 0, bottom: 24, width: copyWidth(copy()), height: 24, x: 0, y: 0, toJSON: () => ({}) });
			pill().getBoundingClientRect = () => ({ left: 300, right: 380, top: 6, bottom: 34, width: 80, height: 28, x: 300, y: 6, toJSON: () => ({}) });
		};
		sized();
		// The copy is the line's words and mark, never seen and never a key.
		expect(copy().getAttribute("aria-hidden")).toBe("true");
		expect(copy().tagName).toBe("SPAN");
		expect(copy().textContent).toBe("Opus 5.5");
		document.documentElement.dataset["input"] = "keys";
		await act(async () => pill().querySelector<HTMLButtonElement>("button.name-pill-who")!.focus());
		expect(grown()).toBe(true);
		const room = () => Number.parseFloat(pill().style.getPropertyValue("--line-room"));
		const grow = () => Number.parseFloat(pill().style.getPropertyValue("--grow"));
		// Words narrower than the pill: it grows only enough for its round ends to clear the face.
		expect(room()).toBe(72);
		expect(grow()).toBe(8);
		// The effort arrives from the agent's session after the pill is drawn: the island widens to it, the same either side.
		await draw("Opus 5.5 · High");
		sized();
		await draw("Opus 5.5 · High");
		expect(copy().textContent).toBe("Opus 5.5 · High");
		expect(room()).toBe(105);
		expect(grow()).toBe((105 + 24 - 80) / 2);
		// The mark's picture lands late and the line grows by it: the copy's size changing is enough.
		markWidth = 20;
		for (const heard of resized) heard();
		expect(room()).toBe(125);
		// Nothing cut while the band has the room.
		expect(pill().style.getPropertyValue("--shift")).toBe("0px");
		Reflect.deleteProperty(globalThis, "ResizeObserver");
	});

	test("a mark is always its own size: no picture's max-width shortens the line around it", () => {
		expect(rule(".mark")).toContain("max-width: none;");
		// Never seen, grown or not: its rule outweighs the grown line's own.
		const copy = css.match(/\.name-pill-split \.name-pill-model\.name-pill-model-measure,\n\t\.name-pill-split\[data-open\] \.name-pill-model\.name-pill-model-measure \{([^}]*)\}/)?.[1] ?? "";
		expect(copy).toContain("max-width: none;");
		expect(copy).toContain("visibility: hidden;");
		expect(copy).toContain("opacity: 0;");
	});

	test("in a thread the crumb is as it was: no second line, nothing on its face", async () => {
		const { ThreadCrumb } = await import("../src/components/NamePill");
		await act(async () => root.render(<ThreadCrumb entry={entry()} title="Reschedule the dentist" standing={null} onBack={() => {}} />));
		expect(container.querySelector(".name-pill-model, .face-badge, .mark")).toBeNull();
	});

	test("the mark on the second line is the agent's, or for Hotline Agent the model's maker's", async () => {
		const { agentMark } = await import("../src/ui/Mark");
		expect(agentMark("claude-acp", "sonnet")).toBe("anthropic");
		expect(agentMark("codex-acp", "gpt-5")).toBe("openai");
		expect(agentMark("antigravity-acp", "gemini-4-neon")).toBe("google");
		expect(agentMark("hotline", "anthropic#work/claude-opus")).toBe("anthropic");
		expect(agentMark("some-new-agent", "x")).toBeNull();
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
