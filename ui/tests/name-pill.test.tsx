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
	backgroundWork: false, sessionCheckpoints: [], createdAt: 1, updatedAt: 1,
};
const session = (state: SessionState): SessionInfo => ({
	personaId: persona.id, state, contextRestored: false, models: [], modes: [], configs: [], slashCommands: [],
	capabilities: { activeInput: false, loadSession: false, resume: false, fork: false, mcpHttp: false, image: false, additionalDirectories: false },
});
const entry = (state: SessionState = "ready"): RosterEntry => ({ persona, session: session(state), waiting: false, drawing: false });

describe("what the pill says under the name", () => {
	test("nothing while all is well: at rest, working, or stopped (a session is plumbing the window never reports)", () => {
		for (const state of ["idle", "ready", "thinking", "stopped"] as const) expect(conversationLine("open", entry(state), "up")).toBeNull();
	});

	test("the wire only once the desk is away or too old (calm.ts), then a teammate starting or failed, as the rail's vital says it", () => {
		// A drop, a connect in progress, and reconnecting past the grace say nothing: the ring says that.
		for (const calm of ["up", "starting", "reconnecting"] as const) {
			expect(conversationLine("connecting", entry(), calm)).toBeNull();
			expect(conversationLine("closed", entry(), calm)).toBeNull();
		}
		expect(conversationLine("closed", entry("thinking"), "away")).toEqual({ text: "Can't reach desk", tone: "needs" });
		expect(conversationLine("outdated", entry(), "up")).toEqual({ text: "Needs a newer Hotline", tone: "danger" });
		expect(conversationLine("open", entry("starting"), "up")).toEqual({ text: "Starting…" });
		expect(conversationLine("open", entry("error"), "up")).toEqual({ text: "Error", tone: "danger" });
	});

	test("a desk away says its short name when the window knows one, and the old words when not; the timing is calm.ts's, unchanged", () => {
		expect(conversationLine("closed", entry(), "away", false, "grizzly")).toEqual({ text: "Can't reach grizzly", tone: "needs" });
		expect(conversationLine("closed", entry(), "away", false, "")).toEqual({ text: "Can't reach desk", tone: "needs" });
		// A blip, a connect and reconnecting still say nothing, name or not: the ring says that.
		for (const calm of ["up", "starting", "reconnecting"] as const) expect(conversationLine("closed", entry(), calm, false, "grizzly")).toBeNull();
		expect(conversationLine("closed", entry(), "away", true, "grizzly")).toEqual({ text: "Unpaired", tone: "danger" });
	});

	/* The version floor (task-606): a desk on 0.52 or older is kept and not opened; the pill says what
	 * to do in at most five words, naming the desk as the rail does, and says it whatever the wire. */
	test("a desk on 0.52 or older says to update it, by its short name when the window knows one", () => {
		for (const calm of ["up", "starting", "reconnecting", "away"] as const) {
			expect(conversationLine("connecting", entry(), calm, false, "grizzly", true)).toEqual({ text: "Update grizzly first", tone: "needs" });
			expect(conversationLine("connecting", entry(), calm, false, "", true)).toEqual({ text: "Update that desk first", tone: "needs" });
		}
		for (const line of ["Update grizzly first", "Update that desk first"]) expect(line.split(" ").length).toBeLessThanOrEqual(5);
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
		// An arrow leads the key, before the face: it says this is the way back.
		expect(back.firstElementChild?.classList.contains("name-crumb-arrow")).toBe(true);
		expect(crumb.querySelectorAll("button")).toHaveLength(1);
		expect(crumb.querySelector(".name-crumb-title")?.textContent).toBe("Reschedule the dentist");
		expect(crumb.querySelector(".name-crumb-standing")?.getAttribute("data-tone")).toBe("needs");
		await act(async () => back.click());
		expect(backs).toEqual([1]);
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
		// One calm strip (owner, 2026-11-30): the band is the window's 40px top line, the pill and the menu's key one height.
		// That height is a pixel more all round than a key's 28 (owner, 2026-12-02): at 28 the face sat tight in the pill.
		expect(rule(".band-float")).toContain("height: 40px;");
		expect(rule(".name-pill")).toContain("height: 30px;");
		expect(rule(".name-pill")).toContain("border-radius: 15px;");
		// Its ring is a border (.lifted), its width given back out of the padding: the face and words stand 13 and 5 in.
		expect(rule(".name-pill")).toContain("padding: 0 calc(13px - var(--hairline)) 0 calc(5px - var(--hairline));");
		expect(lifted).toContain("border: var(--hairline) solid var(--line);");
		// Counting running threads, the key has a faint line round it; at rest and open it has none.
		expect(rule('.menu-key:has(> .menu-key-count):not([aria-expanded="true"])')).toContain("border: var(--hairline) solid var(--line-strong);");
		expect(rule(".menu-key")).not.toContain("box-shadow");
		// The menu's key is the pill's height, centred on the same line.
		expect(rule(".menu-key")).toContain("height: 30px;");
		expect(rule(".menu-key-host > .menu-key")).toContain("top: 5px;");
	});

	test("lets the conversation run under it to the window's top", () => {
		expect(rule(".float-head")).toContain("position: absolute;");
		expect(css).toMatch(/\n\.conversation:not\(:has\(\.call-strip\)\) \.tape-column \{\n\tpadding-top: 64px;\n\}/);
		// What scrolls fades out under the band, solid under its line and gone 24px below it.
		expect(css).toMatch(/\n\.conversation:not\(:has\(\.call-strip\)\) \.scroller::before \{[^}]*background: linear-gradient\(to bottom, var\(--canvas\) 0, var\(--canvas\) 40px, transparent\);/);
	});
});
