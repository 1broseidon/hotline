import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import type { Root } from "react-dom/client";
import type { Persona, RosterEntry, SessionInfo } from "../src/generated/contract";
import { installDom } from "./dom";

// The menu's key stays on the band's line during a call (owner, 2026-12-08:
// "Move the hamburger menu up and out of the talking box"). The band keeps the
// window's top line with the pill, where the key stands at rest, and the
// call's line hangs under it in every call state. The key's place itself is
// CSS (index.css, `.menu-key-host > .menu-key`): pinned here by the rules, not
// by a measured layout, which happy-dom does not do.

Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }) } });
const { ConversationBand } = await import("../src/components/Conversation");
const { CallBar } = await import("../src/components/Call");
const { Call, restartCall, closeCall } = await import("../src/voice/call");

const persona = (id: string, name: string): Persona => ({
	id, name, goal: "", backendId: "hotline", cwd: "/work",
	mcpPolicy: { mode: "none", serverIds: [] }, skillPolicy: { mode: "none", names: [] },
	backgroundWork: false, sessionCheckpoints: [], createdAt: 1, updatedAt: 1,
});
const session = (personaId: string): SessionInfo => ({
	personaId, state: "ready", contextRestored: false, models: [], modes: [], configs: [], slashCommands: [],
	capabilities: { activeInput: false, loadSession: false, resume: false, fork: false, mcpHttp: false, image: false, additionalDirectories: false },
});
const mabel: RosterEntry = { persona: persona("mabel", "Mabel"), session: session("mabel"), waiting: false, drawing: false };
const fig: RosterEntry = { persona: persona("fig", "Fig"), session: session("fig"), waiting: false, drawing: false };

const css = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
const rule = (selector: string) => css.match(new RegExp(`\\n\\t${selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} \\{([^}]*)\\}`))?.[1] ?? "";

let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
/** The call this test put on the line, put down without the audio a real hang-up closes. */
let live: InstanceType<typeof Call> | null = null;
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
	if (live !== null) Object.assign(live, { hangUp() {} });
	live = null;
	closeCall();
	await teardown();
});

/** The one call on the line, to `target`, held in `phase` without a desk. */
async function onCall(target: { personaId: string; name: string }, phase: string) {
	const call = new Call({ command: async () => null, subscribe: () => () => {} }, () => target.name, undefined, undefined, { target });
	const set = (patch: object) => (call as unknown as { set(patch: object): void }).set(patch);
	Object.assign(call, { start: async () => set({ phase, clock: { base: 25_000, since: null } }) });
	live = call;
	await act(async () => void (await restartCall({ redial: () => call } as never)));
	return call;
}

async function draw(target: { personaId: string; name: string }, phase: string) {
	const call = await onCall(target, phase);
	const bar = <CallBar call={call} names={() => target.name} roster={[mabel, fig]} onOpenTeammate={() => {}} bare={target.personaId === "mabel"} />;
	await act(async () => root.render(<ConversationBand callBar={bar} pill={<button type="button" className="name-pill">Mabel</button>} />));
}

describe("on a call, the band keeps its line and the call's line hangs under it", () => {
	for (const phase of ["connecting", "listening", "hearing", "thinking", "speaking", "held", "reconnecting"]) {
		test(`a call to this teammate, ${phase}: the band with the pill first, the call's line after it, holding none of the band`, async () => {
			await draw({ personaId: "mabel", name: "Mabel" }, phase);
			const [band, strip] = [...container.children];
			expect(band?.className).toBe("band band-float");
			expect(band?.querySelector(".band-zone-pill .name-pill")?.textContent).toBe("Mabel");
			expect(strip?.className).toBe("call-strip");
			expect(strip?.querySelector(".band, .name-pill")).toBeNull();
			// The band names them: the line says the call's state, not the name.
			expect(strip?.querySelector(".call-bar-name")).toBeNull();
			expect(strip?.querySelector(".call-strip-word")).not.toBeNull();
			expect(strip?.querySelector('[aria-label="Hang up"]')).not.toBeNull();
		});
	}

	test("with what was said open, it opens under the line, in the line's own flow, and the band stays where it was", async () => {
		await draw({ personaId: "mabel", name: "Mabel" }, "listening");
		await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="What was said"]')?.click());
		const [band, strip] = [...container.children];
		expect(band?.className).toBe("band band-float");
		// Under the row, inside the line: it pushes what follows down, nothing is laid over it.
		expect([...(strip?.children ?? [])].map((child) => child.className)).toEqual(["call-strip-row", "call-said"]);
		expect(strip?.querySelector(".call-said > .call-said-label")?.textContent).toBe("What was said");
		expect(strip?.querySelector(".call-said > .call-transcript")).not.toBeNull();
		for (const selector of [".call-strip", ".call-said", ".call-said > .call-transcript"]) {
			expect(rule(selector)).not.toMatch(/position: (absolute|fixed)/);
		}
	});

	test("a call to another teammate: the pill on the band, their name on the call's line", async () => {
		await draw({ personaId: "fig", name: "Fig" }, "listening");
		const [band, strip] = [...container.children];
		expect(band?.querySelector(".name-pill")?.textContent).toBe("Mabel");
		expect(strip?.className).toBe("call-strip");
		expect(strip?.querySelector(".band")).toBeNull();
		expect(strip?.querySelector(".call-bar-name")?.textContent).toBe("Fig");
	});

	test("with no call there is only the band", async () => {
		await act(async () => root.render(<ConversationBand pill={<button type="button" className="name-pill">Mabel</button>} />));
		expect([...container.children].map((child) => child.className)).toEqual(["band band-float"]);
	});
});

describe("the menu's key on a call", () => {
	test("stands where it rests: no rule moves it for a call, the line makes no room for it", () => {
		expect(rule(".menu-key-host > .menu-key")).toContain("top: 5px;");
		// Every rule naming the key, none naming the call's line.
		for (const [selector] of css.matchAll(/[^{}\n]*\.menu-key[^{}]*\{/g)) expect(selector).not.toMatch(/call-(strip|head)/);
		expect(css).not.toContain("--chrome-drop");
	});

	test("the line is 40px under the band's 40px line, on the conversation's column", () => {
		expect(rule(".band-float")).toContain("height: 40px;");
		const row = rule(".call-strip-row");
		expect(row).toContain("height: 40px;");
		// The tape's column: 46rem, 24px in (Conversation.tsx `tape-column … max-w-[46rem] px-6`).
		expect(row).toContain("max-width: 46rem;");
		expect(row).toContain("padding: 0 24px;");
	});
});
