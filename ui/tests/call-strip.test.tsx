import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { Persona, RosterEntry, SessionInfo } from "../src/generated/contract";
import { installDom } from "./dom";

// The call's line (owner 2026-12-08, round 3): what it shows in each state,
// Cut in beside the keys while the teammate talks, the three keys in one
// order, and what goes first when the line is narrow (callStrip.ts).

Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }) } });
const { CallBar } = await import("../src/components/Call");
const { Call } = await import("../src/voice/call");
const { keysWidth, stripPlan, stripWidth, STRIP_GAP, STRIP_GAP_TIGHT, STRIP_PART, STRIP_VOICE } = await import("../src/callStrip");

type Parts = Parameters<typeof stripPlan>[1];
type Plan = ReturnType<typeof stripPlan>;

describe("what the line sheds, and in what order", () => {
	// A name and a state's words, Working, a clock, the voice, and the three keys.
	const parts: Parts = { lead: 100, working: 50, clock: 30, voice: true, needs: [], cut: null, keys: keysWidth(3) };
	const status = (working: boolean, clock: boolean) => 100 + (working ? STRIP_PART + 50 : 0) + (clock ? STRIP_PART + 30 : 0);
	const all = status(true, true) + STRIP_VOICE + keysWidth(3) + 2 * STRIP_GAP;
	const noVoice = status(true, true) + keysWidth(3) + STRIP_GAP;
	const noWorking = status(false, true) + keysWidth(3) + STRIP_GAP;
	const noClock = status(false, false) + keysWidth(3) + STRIP_GAP;
	const tight = status(false, false) + keysWidth(3) + STRIP_GAP_TIGHT;
	const plan = (voice: boolean, working: boolean, clock: boolean, tight = false, squeeze = false): Plan => ({ voice, working, clock, tight, squeeze });

	test("three keys are 32px each, 6px apart; a wider key adds its width", () => {
		expect(keysWidth(3)).toBe(3 * 32 + 2 * 6);
		expect(keysWidth(3, [100])).toBe(3 * 32 + 100 + 3 * 6);
		expect(keysWidth(0)).toBe(0);
	});

	test("the width counts what shows, with one gap between each part", () => {
		expect(stripWidth(parts, { voice: true, working: true, clock: true }, STRIP_GAP)).toBe(all);
		expect(stripWidth({ ...parts, needs: [120], cut: 60 }, { voice: true, working: true, clock: true }, STRIP_GAP)).toBe(all + 120 + 60 + 2 * STRIP_GAP);
	});

	test("the voice goes first, then Working, then the clock, then the gaps, and last a waiting name", () => {
		expect(stripPlan(all, parts)).toEqual(plan(true, true, true));
		expect(stripPlan(all - 1, parts)).toEqual(plan(false, true, true));
		expect(stripPlan(noVoice, parts)).toEqual(plan(false, true, true));
		expect(stripPlan(noVoice - 1, parts)).toEqual(plan(false, false, true));
		expect(stripPlan(noWorking, parts)).toEqual(plan(false, false, true));
		expect(stripPlan(noWorking - 1, parts)).toEqual(plan(false, false, false));
		expect(stripPlan(noClock, parts)).toEqual(plan(false, false, false));
		expect(stripPlan(noClock - 1, parts)).toEqual(plan(false, false, false, true));
		expect(stripPlan(tight, parts)).toEqual(plan(false, false, false, true));
		expect(stripPlan(tight - 1, parts)).toEqual(plan(false, false, false, true, true));
	});

	test("narrowing never brings back what went: each part goes once, in the one order", () => {
		const order: string[] = [];
		let was = stripPlan(Number.POSITIVE_INFINITY, parts);
		for (let width = all + 20; width >= 0; width--) {
			const now = stripPlan(width, parts);
			for (const key of ["voice", "working", "clock"] as const) {
				if (was[key] && !now[key]) order.push(key);
				expect(now[key] && !was[key]).toBe(false);
			}
			for (const key of ["tight", "squeeze"] as const) {
				if (!was[key] && now[key]) order.push(key);
				expect(was[key] && !now[key]).toBe(false);
			}
			was = now;
		}
		expect(order).toEqual(["voice", "working", "clock", "tight", "squeeze"]);
	});

	test("it says only what there is: no Working, clock or voice to show is never shown", () => {
		const bare: Parts = { ...parts, working: null, clock: null, voice: false };
		expect(stripPlan(Number.POSITIVE_INFINITY, bare)).toEqual(plan(false, false, false));
		// With no Working to shed, the clock is next to go.
		const noWork: Parts = { ...parts, working: null };
		expect(stripPlan(noWorking, noWork)).toEqual(plan(false, false, true));
	});

	test("a waiting teammate and Cut in take their room before anything of the status", () => {
		const busy: Parts = { ...parts, needs: [140], cut: 70 };
		expect(stripPlan(all, busy).voice).toBe(false);
		expect(stripPlan(all + 140 + 70 + 2 * STRIP_GAP, busy)).toEqual(plan(true, true, true));
	});

	test("one width, one answer", () => {
		for (const width of [200, 300, 400, 500]) expect(stripPlan(width, parts)).toEqual(stripPlan(width, parts));
	});
});

const persona = (id: string, name: string): Persona => ({
	id, name, goal: "", backendId: "hotline", cwd: "/work",
	mcpPolicy: { mode: "none", serverIds: [] }, skillPolicy: { mode: "none", names: [] },
	backgroundWork: false, sessionCheckpoints: [], createdAt: 1, updatedAt: 1,
});
const session = (personaId: string, state: SessionInfo["state"] = "ready"): SessionInfo => ({
	personaId, state, contextRestored: false, models: [], modes: [], configs: [], slashCommands: [],
	capabilities: { activeInput: false, loadSession: false, resume: false, fork: false, mcpHttp: false, image: false, additionalDirectories: false },
});
const row = (id: string, name: string, state?: SessionInfo["state"]): RosterEntry => ({ persona: persona(id, name), session: session(id, state), waiting: false, drawing: false });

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

const LIVE = ["connecting", "listening", "hearing", "thinking", "speaking", "held", "reconnecting"] as const;
type Phase = (typeof LIVE)[number] | "ended";

/** A call to Mabel held in `phase`, its interrupts counted, drawn under her band (or not). */
async function draw(phase: Phase, extra: object = {}, { bare = true, roster = [row("mabel", "Mabel")] }: { bare?: boolean; roster?: RosterEntry[] } = {}) {
	const call = new Call({ command: async () => null, subscribe: () => () => {} }, (id) => ({ mabel: "Mabel", fig: "Fig" })[id], undefined, undefined, { target: { personaId: "mabel", name: "Mabel" } });
	(call as unknown as { set(patch: object): void }).set({ phase, clock: { base: 25_000, since: null }, ...extra });
	const counts = { interrupt: 0, hold: [] as boolean[], hangUp: 0, dismissed: [] as string[], opened: [] as string[] };
	Object.assign(call, {
		interrupt: () => void counts.interrupt++,
		hold: async (on: boolean) => void counts.hold.push(on),
		hangUp: () => void counts.hangUp++,
		dismissCard: (id: string) => void counts.dismissed.push(id),
	});
	await act(async () => root.render(<CallBar call={call} names={() => undefined} roster={roster} onOpenTeammate={(id) => counts.opened.push(id)} bare={bare} />));
	return counts;
}
const q = <T extends Element = HTMLButtonElement>(selector: string) => container.querySelector<T>(selector);
const keys = () => [...container.querySelectorAll<HTMLButtonElement>(".call-keys > button")].map((key) => key.getAttribute("aria-label"));
const WORDS: Record<Phase, string> = { connecting: "Calling", listening: "Listening", hearing: "Hearing you", thinking: "Thinking", speaking: "Speaking", held: "On hold", reconnecting: "Reconnecting", ended: "Ended" };

describe("the call's line in each state", () => {
	for (const phase of LIVE) {
		test(`${phase}: its mark, its words, Cut in only while they talk, and the three keys in their order`, async () => {
			await draw(phase);
			const glyph = q<HTMLSpanElement>(".call-glyph");
			expect(glyph?.getAttribute("data-state")).toBe(phase === "held" || phase === "reconnecting" ? "off" : "on");
			expect(glyph?.hasAttribute("data-breath")).toBe(phase === "connecting" || phase === "reconnecting");
			expect(glyph?.getAttribute("aria-hidden")).toBe("true");
			expect(q(".call-strip-word")?.textContent).toBe(WORDS[phase]);
			expect(q(".call-strip-word [aria-live]")?.textContent).toBe(WORDS[phase]);
			// The clock runs once the line is up; the voice with it.
			expect(q(".call-bar-clock") !== null).toBe(phase !== "connecting");
			expect(q(".call-voice") !== null).toBe(phase !== "connecting");
			const cutting = phase === "speaking" || phase === "thinking";
			expect(q(".call-cut") !== null).toBe(cutting);
			expect(keys()).toEqual(["What was said", phase === "held" ? "Resume" : "Hold", "Hang up"]);
			// Cut in stands just left of the keys, never among them.
			if (cutting) expect(q(".call-cut")?.nextElementSibling?.className).toBe("call-keys");
			const hold = q('[aria-label="Hold"], [aria-label="Resume"]');
			expect(hold?.disabled).toBe(phase === "connecting");
			expect(hold?.getAttribute("aria-pressed")).toBe(String(phase === "held"));
			expect(hold?.title).toBe(phase === "held" ? "Resume" : "Hold");
			expect(q('[aria-label="Hang up"]')?.title).toBe("Hang up");
			expect(q(".call-trouble")).toBeNull();
		});
	}

	test("ended on trouble: a red cross, the trouble's words, and What was said, Call again and Close", async () => {
		await draw("ended", { trouble: "No microphone found. Connect one or pick it in your computer's sound settings, then try again." });
		expect(q(".call-glyph")?.getAttribute("data-state")).toBe("broken");
		expect(q(".call-trouble")?.textContent).toContain("No microphone");
		expect(q(".call-strip-word")).toBeNull();
		expect(q(".call-cut")).toBeNull();
		expect(keys()).toEqual(["What was said", "Call again", "Close"]);
		expect(q('[aria-label="Call again"]')?.title).toBe("Call again");
		expect(q('[aria-label="Close"]')?.title).toMatch(/^Close \(.+\)$/);
		// It stays to be read; a plain hang-up folds away.
		expect(q("section")?.hasAttribute("data-folding")).toBe(false);
	});

	test("ended plainly: a hollow mark, Ended, and the line folds away", async () => {
		await draw("ended");
		expect(q(".call-glyph")?.getAttribute("data-state")).toBe("off");
		expect(q(".call-strip-word")?.textContent).toBe("Ended");
		expect(keys()).toEqual(["What was said", "Call again", "Close"]);
		expect(q("section")?.hasAttribute("data-folding")).toBe(true);
	});

	test("Working shows while the teammate works, but not while they speak", async () => {
		const working = [row("mabel", "Mabel", "thinking")];
		await draw("listening", {}, { roster: working });
		expect(q(".call-strip-working")?.textContent).toBe("Working");
		await draw("speaking", {}, { roster: working });
		expect(q(".call-strip-working")).toBeNull();
		await draw("listening");
		expect(q(".call-strip-working")).toBeNull();
	});

	test("a call to someone else puts their name before the state", async () => {
		await draw("listening", {}, { bare: false });
		expect(q(".call-bar-status")?.firstElementChild?.textContent).toBe("Mabel");
		expect(q(".call-bar-status")?.firstElementChild?.tagName).toBe("BUTTON");
	});
});

describe("cutting in", () => {
	for (const phase of ["speaking", "thinking"] as const) {
		test(`${phase}: Cut in and the state's words both cut in, through the one call`, async () => {
			const counts = await draw(phase);
			const cut = q(".call-cut");
			expect(cut?.textContent).toBe("Cut in");
			expect(cut?.title).toBe("Stop them talking");
			await act(async () => cut?.click());
			expect(counts.interrupt).toBe(1);
			// The state's words are the pointer's shortcut to the same thing, out of the tab order.
			const word = q(".call-strip-word");
			expect(word?.getAttribute("aria-disabled")).toBe("false");
			expect(word?.tabIndex).toBe(-1);
			expect(word?.title).toBe("Cut in");
			await act(async () => word?.click());
			expect(counts.interrupt).toBe(2);
		});
	}

	for (const phase of ["listening", "hearing", "held", "connecting", "reconnecting"] as const) {
		test(`${phase}: nothing to cut into, so no Cut in and the words do nothing`, async () => {
			const counts = await draw(phase);
			expect(q(".call-cut")).toBeNull();
			const word = q(".call-strip-word");
			expect(word?.getAttribute("aria-disabled")).toBe("true");
			expect(word?.hasAttribute("title")).toBe(false);
			await act(async () => word?.click());
			expect(counts.interrupt).toBe(0);
		});
	}
});

describe("the keys", () => {
	test("Hold holds, Resume resumes, Hang up hangs up", async () => {
		let counts = await draw("listening");
		await act(async () => q('[aria-label="Hold"]')?.click());
		await act(async () => q('[aria-label="Hang up"]')?.click());
		expect(counts.hold).toEqual([true]);
		expect(counts.hangUp).toBe(1);
		counts = await draw("held");
		await act(async () => q('[aria-label="Resume"]')?.click());
		expect(counts.hold).toEqual([false]);
	});
});

describe("someone who needs you", () => {
	test("is a quiet pill on the right that opens their card, before Cut in and the keys", async () => {
		const counts = await draw("speaking", { cards: [{ requestId: "r1", personaId: "fig" }] });
		const needs = q(".call-needs");
		expect(needs?.textContent).toBe("Figneeds you");
		expect(needs?.title).toBe("Open the card");
		expect([...(q<HTMLSpanElement>(".call-strip-right")?.children ?? [])].map((child) => child.className)).toEqual(["call-needs", "call-cut", "call-keys"]);
		await act(async () => needs?.click());
		expect(counts.dismissed).toEqual(["r1"]);
		expect(counts.opened).toEqual(["fig"]);
	});
});
