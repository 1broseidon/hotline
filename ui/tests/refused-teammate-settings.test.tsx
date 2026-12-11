import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import { useState } from "react";
import type { Root } from "react-dom/client";
import type { AlwaysGrant, CapabilityOptions, Persona, SessionConfig, SessionInfo, SkillEntry, SpendingBudget } from "../src/generated/contract";
import type { RosterEntry } from "../src/wire";
import { installDom } from "./dom";

// When the desk refuses a change (a remote desk away, the core saying no),
// the control that made it shows what is still set, and the refusal is said
// where the change was made: no pane says the desk is away for it, so a
// control that kept the refused value would look as if the change took.

// Rendering needs the shell's platform and motion preference, not a live desk.
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }) } });
const { Teammate } = await import("../src/components/Teammate");
const { SettingsPage: TeammatePage } = await import("../src/components/teammate/Pages");
const { ModelOf } = await import("./model-page");
const { MenuPageView } = await import("../src/components/MenuPages");
const { BudgetPage } = await import("../src/components/Budgets");
const { CallSettings, ListenForPage } = await import("../src/components/UseFor");
const { SkillsSection } = await import("../src/components/Skills");
const { hearOnThisMac } = await import("../src/voice/hearing");
const { wire } = await import("../src/wire");
const { replaceDesks } = await import("../src/desks");

const AWAY = "The desk is unreachable. Try again when it reconnects.";

const session: SessionInfo = {
	personaId: "ada", state: "idle", contextRestored: false, models: [], modes: [], configs: [], slashCommands: [],
	capabilities: { activeInput: false, loadSession: false, resume: false, fork: false, mcpHttp: false, image: false, additionalDirectories: false },
};
const persona: Persona = {
	id: "ada", name: "Ada", goal: "Answers the post", backendId: "hotline", cwd: "/work/ada", reach: "workspace",
	mcpPolicy: { mode: "none", serverIds: [] }, skillPolicy: { mode: "none", names: [] },
	backgroundWork: false, sessionCheckpoints: [], createdAt: 1, updatedAt: 1,
};
const entry = (who: Persona, always?: AlwaysGrant[], info: SessionInfo = session): RosterEntry => ({
	persona: who,
	session: { ...info, personaId: who.id },
	waiting: false,
	drawing: false,
	...(always !== undefined ? { always } : {}),
});

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

type Call = { cmd: string; params: Record<string, unknown> };
let calls: Call[];
/** What the desk answers, by command; a function is asked with the params. */
let answers: Record<string, unknown>;
/** The commands the desk refuses. */
let refusing: Set<string>;
let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let restores: (() => void)[];
let teardown: () => Promise<void>;
let dom: ReturnType<typeof installDom>["dom"];

beforeEach(async () => {
	restores = [];
	({ dom, teardown } = installDom({ ResizeObserver: NoResize, requestAnimationFrame: () => 0, cancelAnimationFrame: () => {} }));
	replaceDesks([{ id: "local", name: "This computer", kind: "local", origin: "", token: "" }]);
	calls = [];
	answers = {};
	refusing = new Set();
	const command = spyOn(wire, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
		calls.push({ cmd, params });
		if (refusing.has(cmd)) throw new Error(AWAY);
		const answer = answers[cmd];
		if (typeof answer === "function") return (answer as (params: Record<string, unknown>) => unknown)(params);
		if (answer !== undefined) return answer;
		if (cmd === "computer.status") return { state: "absent" };
		return [];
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

const text = () => container.textContent ?? "";
const sent = (cmd: string) => calls.filter((call) => call.cmd === cmd);

async function render(node: React.ReactNode) {
	await act(async () => {
		root.render(node);
	});
	await settle();
}
/** Lets the desk's answers, and what they set, land. */
async function settle() {
	await act(async () => {
		await new Promise((resolve) => setTimeout(resolve, 0));
	});
}
function type(field: HTMLInputElement | HTMLTextAreaElement, value: string) {
	const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value")!.set!;
	setter.call(field, value);
	field.dispatchEvent(new window.Event("input", { bubbles: true }));
}
/** Types into a field and leaves it, which is what saves it. */
async function typeAndLeave(field: HTMLInputElement | HTMLTextAreaElement, value: string) {
	await act(async () => type(field, value));
	await act(async () => {
		field.dispatchEvent(new window.FocusEvent("focusout", { bubbles: true }));
	});
	await settle();
}
function field<T extends Element = HTMLInputElement>(selector: string): T {
	const found = container.querySelector<T>(selector);
	if (!found) throw new Error(`Missing ${selector}: ${text()}`);
	return found;
}

describe("a teammate's first page", () => {
	const mount = (who: Persona = persona, always?: AlwaysGrant[]) =>
		render(<Teammate persona={who} jobs={[]} roster={[entry(who, always)]} onSection={() => {}} onOpenInbox={() => {}} onDeleted={() => {}} />);

	test("a refused name goes back to the teammate's own, and the refusal is said", async () => {
		refusing.add("persona.update");
		await mount();
		const name = field('input[aria-label="Name"]');
		await typeAndLeave(name, "Ophelia");
		expect(sent("persona.update").at(-1)?.params).toEqual({ id: "ada", patch: { name: "Ophelia" } });
		expect(name.value).toBe("Ada");
		expect(field(".settings-refusal").textContent).toBe(AWAY);
	});

	test("a refused goal goes back to the teammate's own, and the refusal is said", async () => {
		refusing.add("persona.update");
		await mount();
		const goal = field<HTMLTextAreaElement>('textarea[aria-label="Goal"]');
		await typeAndLeave(goal, "Keeps the books");
		expect(sent("persona.update").at(-1)?.params).toEqual({ id: "ada", patch: { goal: "Keeps the books" } });
		expect(goal.value).toBe("Answers the post");
		expect(field(".settings-refusal").textContent).toBe(AWAY);
	});

	test("a goal left while the name is still saving is sent after it, not dropped", async () => {
		let answer: () => void = () => {};
		answers["persona.update"] = () => new Promise((resolve) => (answer = () => resolve(persona)));
		await mount();
		await typeAndLeave(field('input[aria-label="Name"]'), "Ophelia");
		await typeAndLeave(field<HTMLTextAreaElement>('textarea[aria-label="Goal"]'), "Keeps the books");
		// One change at a time: the goal waits for the name's answer.
		expect(sent("persona.update").map((call) => call.params["patch"])).toEqual([{ name: "Ophelia" }]);
		await act(async () => answer());
		await settle();
		expect(sent("persona.update").map((call) => call.params["patch"])).toEqual([{ name: "Ophelia" }, { goal: "Keeps the books" }]);
	});

});

describe("a teammate's Computer page", () => {
	const computing: Persona = { ...persona, computer: { enabled: true, image: "ghcr.io/hotline/computer:1", memory: "2048m", cpus: 2, pids: 100 } };
	const mount = () => render(<TeammatePage section="computer" persona={computing} session={session} jobs={[]} roster={[entry(computing)]} />);
	const refusal = () => field(".settings-refusal").textContent;

	beforeEach(() => {
		answers["computer.capacity"] = { runtime: "docker", cpus: 8, memoryBytes: 16 * 1024 ** 3, source: "runtime" };
		refusing.add("persona.update");
	});

	test("a refused image goes back to the one it has, and the refusal is said", async () => {
		await mount();
		const image = field("#edit-computer-image");
		await typeAndLeave(image, "ghcr.io/hotline/computer:2");
		expect(sent("persona.update").at(-1)?.params["patch"]).toEqual({ computer: { ...computing.computer, image: "ghcr.io/hotline/computer:2" } });
		expect(image.value).toBe("ghcr.io/hotline/computer:1");
		expect(refusal()).toBe(AWAY);
	});

	test("a refused process limit goes back to the one it has, and the refusal is said", async () => {
		await mount();
		const pids = field("#edit-computer-pids");
		await typeAndLeave(pids, "4096");
		expect(sent("persona.update").at(-1)?.params["patch"]).toEqual({ computer: { ...computing.computer, pids: 4096 } });
		expect(pids.value).toBe("100");
		expect(refusal()).toBe(AWAY);
	});

	for (const [title, id, moved, patch, kept] of [
		["memory", "#edit-computer-memory", "4096", { memory: "4096m" }, "2048"],
		["CPU", "#edit-computer-cpus", "4", { cpus: 4 }, "2"],
	] as const) {
		test(`a refused ${title} slider goes back to where it was, and the refusal is said`, async () => {
			await mount();
			const slider = field(id);
			await act(async () => type(slider, moved));
			expect(slider.value).toBe(moved);
			// Let go by the keyboard, which is where a slider saves.
			await act(async () => {
				slider.dispatchEvent(new window.KeyboardEvent("keyup", { key: "ArrowRight", bubbles: true }));
			});
			await settle();
			const asked = sent("persona.update").at(-1)?.params["patch"] as { computer: Record<string, unknown> };
			expect(asked.computer).toMatchObject(patch);
			expect(slider.value).toBe(kept);
			expect(refusal()).toBe(AWAY);
		});
	}
});

describe("the Model page", () => {
	const effort: SessionConfig = { id: "effort", name: "Effort", category: "effort", currentId: "medium", options: ["low", "medium", "high"].map((id) => ({ id, name: id[0]!.toUpperCase() + id.slice(1) })) };
	const fast: SessionConfig = { id: "fast", name: "Fast", category: "fast", currentId: "off", options: [{ id: "off", name: "Standard" }, { id: "on", name: "Fast" }] };
	const speeds: SessionConfig = { ...fast, options: [...fast.options, { id: "ultrafast", name: "Ultrafast" }] };
	const context: SessionConfig = { id: "context", name: "Context", category: "context", currentId: "300k", options: [{ id: "300k", name: "300K" }, { id: "1m", name: "1M" }] };
	const running = (configs: SessionConfig[]): RosterEntry =>
		entry(persona, undefined, { ...session, state: "ready", configs, models: [{ id: "openai-codex/gpt-6", name: "GPT-6" }], currentModelId: "openai-codex/gpt-6" });

	/** The page with what it hands up said under it, as the conversation says it under its band. */
	function Said({ row }: { row: RosterEntry }) {
		const [said, setSaid] = useState<string | null>(null);
		return (
			<>
				<ModelOf entry={row} models={[]} onSaid={setSaid} />
				{said !== null && <p className="said">{said}</p>}
			</>
		);
	}
	const page = () => field<HTMLElement>("section.model-page");
	const said = () => container.querySelector(".said")?.textContent ?? null;
	const radios = (label: string) => [...page().querySelectorAll<HTMLButtonElement>(`fieldset[aria-label="${label}"] [role="radio"]`)];
	const checked = (label: string) => radios(label).find((one) => one.getAttribute("aria-checked") === "true")?.textContent;

	beforeEach(() => {
		refusing.add("session.set_config");
	});

	test("a refused effort goes back to the level in use at once, and the refusal is said", async () => {
		await render(<Said row={running([effort])} />);
		const stops = () => [...page().querySelectorAll<HTMLButtonElement>(".effort-stops button")];
		await act(async () => stops()[2]!.click());
		await settle();
		expect(sent("session.set_config").at(-1)?.params).toEqual({ personaId: "ada", configId: "effort", value: "high" });
		expect(stops().map((one) => one.hasAttribute("data-on"))).toEqual([false, true, false]);
		expect(said()).toBe(AWAY);
	});

	test("a refused Fast switch goes back off at once, and the refusal is said", async () => {
		await render(<Said row={running([effort, fast])} />);
		const toggle = () => page().querySelector<HTMLButtonElement>('[role="switch"]')!;
		await act(async () => toggle().click());
		await settle();
		expect(sent("session.set_config").at(-1)?.params).toEqual({ personaId: "ada", configId: "fast", value: "on" });
		expect(toggle().getAttribute("aria-checked")).toBe("false");
		expect(said()).toBe(AWAY);
	});

	test("a refused speed and a refused context go back at once, and the refusal is said", async () => {
		await render(<Said row={running([effort, speeds, context])} />);
		await act(async () => radios("Speed")[2]!.click());
		await settle();
		expect(sent("session.set_config").at(-1)?.params).toEqual({ personaId: "ada", configId: "fast", value: "ultrafast" });
		expect(checked("Speed")).toBe("Standard");
		expect(said()).toBe(AWAY);
		await act(async () => radios("Context")[1]!.click());
		await settle();
		expect(sent("session.set_config").at(-1)?.params).toEqual({ personaId: "ada", configId: "context", value: "1m" });
		expect(checked("Context")).toBe("300K");
		expect(said()).toBe(AWAY);
	});
});

describe("the Agent page's permissions", () => {
	/** The page with what it hands up said under it, as the conversation says it under its band. */
	function Said({ row }: { row: RosterEntry }) {
		const [said, setSaid] = useState<string | null>(null);
		return (
			<>
				<MenuPageView page={{ kind: "model" }} entry={row} roster={[row]} jobs={[]} models={[]} onPage={() => {}} onBack={() => {}} onSaid={setSaid} onProviders={() => {}}
					onOpenThread={() => {}} onOpenTeammateThread={() => {}} onFollowUp={() => {}} onGoToCard={() => {}} onAskLoop={() => {}} onDeleted={() => {}} />
				{said !== null && <p className="said">{said}</p>}
			</>
		);
	}
	const said = () => container.querySelector(".said")?.textContent ?? null;

	test("Whole machine refused stays off, says the refusal, and never says who will ask once there", async () => {
		refusing.add("persona.update");
		await render(<Said row={entry(persona, [{ from: "bob", footings: ["hotline"], inForce: false }])} />);
		const permissions = field(".agent-permissions");
		const machine = [...permissions.querySelectorAll(".group-row, label")].find((node) => node.textContent?.includes("Whole machine"))!.querySelector("input")!;
		await act(async () => machine.click());
		await settle();
		expect(sent("persona.update").at(-1)?.params).toEqual({ id: "ada", patch: { reach: "machine" } });
		expect(machine.checked).toBe(false);
		expect(text()).not.toContain("will ask once");
		expect(said()).toBe(AWAY);
	});

	test("a refused mode stays as it was, and the refusal is said", async () => {
		refusing.add("session.set_mode");
		const onClaude: Persona = { ...persona, backendId: "claude-acp" };
		await render(<Said row={entry(onClaude, undefined, { ...session, modes: [{ id: "default", name: "Ask first" }, { id: "plan", name: "Plan" }], currentModeId: "default" })} />);
		const picker = field<HTMLButtonElement>('.agent-permissions button[aria-label="Mode"]');
		await act(async () => picker.click());
		const plan = [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((item) => item.textContent?.includes("Plan"))!;
		await act(async () => plan.click());
		await settle();
		expect(sent("session.set_mode")).toEqual([{ cmd: "session.set_mode", params: { personaId: "ada", modeId: "plan" } }]);
		expect(field<HTMLButtonElement>('.agent-permissions button[aria-label="Mode"]').title).toBe("Ask first");
		expect(said()).toBe(AWAY);
	});
});

describe("a budget's page", () => {
	const budget: SpendingBudget = { kind: "chat", dayUsd: 10, monthUsd: null, spentDayUsd: 1, spentMonthUsd: 4, lines: [] };

	test("a refused daily limit goes back to the one set, and the refusal is said in our words with the desk's behind them", async () => {
		refusing.add("settings.update");
		let changed = 0;
		await render(<BudgetPage budget={budget} spending={{ budgets: [budget] }} where={undefined} onBack={() => {}} onChanged={() => (changed += 1)} />);
		const daily = field('input[aria-label="Chat daily limit"]');
		await typeAndLeave(daily, "25");
		expect(sent("settings.update")).toHaveLength(1);
		expect(daily.value).toBe("10.00");
		expect(field(".refusal-message").textContent).toBe("Couldn't save the limit");
		await act(async () => [...container.querySelectorAll("button")].find((node) => node.textContent === "Details")!.click());
		expect(field(".refusal-detail").textContent).toBe(AWAY);
		// Nothing reads the limits again, so the row outside keeps the desk's.
		expect(changed).toBe(0);
	});
});

describe("Voice's call settings", () => {
	const options: CapabilityOptions = {
		images: { options: [] },
		stt: { options: [{ providerId: "openai", providerName: "OpenAI", models: [{ id: "gpt-4o-transcribe" }] }] },
		tts: { options: [] },
		dispatcher: { options: [] },
		spending: { budgets: [] },
	} as unknown as CapabilityOptions;

	test("Transcription moved off this Mac and refused still hears on this Mac, and the refusal is said", async () => {
		// A Mac window with the system's recognizer.
		Object.assign(dom, {
			__hotlineDesk: { platform: "macos" },
			__TAURI_INTERNALS__: { invoke: async (cmd: string) => (cmd === "speech_capability" ? { available: true, onDevice: true, engine: "apple" } : null) },
		});
		refusing.add("settings.update");
		await render(<CallSettings options={options} voice={undefined} onChanged={() => {}} />);
		expect(hearOnThisMac()).toBe(true);
		expect(text()).toContain("Apple speech · free");
		await act(async () => field<HTMLButtonElement>('button[aria-label="Transcription"]').click());
		const item = [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((node) => node.textContent?.includes("gpt-4o-transcribe"));
		expect(item).toBeDefined();
		await act(async () => item!.click());
		await settle();
		expect(sent("settings.update")).toHaveLength(1);
		expect(hearOnThisMac()).toBe(true);
		expect(text()).toContain("Apple speech · free");
		expect(field(".refusal-message").textContent).toBe("Couldn't save the choice");
	});

	test("refused words to listen for keep the page, the words typed, and say the refusal", async () => {
		refusing.add("settings.update");
		let backs = 0;
		await render(<ListenForPage voice={{}} back={{ label: "Voice", onBack: () => (backs += 1) }} where={undefined} onChanged={() => {}} />);
		const words = field("#listen-for");
		await act(async () => type(words, "Ophelia, Kubernetes"));
		await act(async () => [...container.querySelectorAll("button")].find((node) => node.textContent === "Save")!.click());
		await settle();
		expect(sent("settings.update")).toHaveLength(1);
		expect(backs).toBe(0);
		expect(field("#listen-for").value).toBe("Ophelia, Kubernetes");
		expect(field(".refusal-message").textContent).toBe("Couldn't save the words");
	});
});

describe("Skills", () => {
	test("Make all available refused part way shows the skills that landed on, and says the refusal", async () => {
		const offered = new Set<string>();
		const skill = (name: string): SkillEntry => ({ name, description: `${name} things`, source: "home", path: `/skills/${name}`, offered: offered.has(name) }) as SkillEntry;
		answers["skills.list"] = () => ["alpha", "beta", "gamma"].map(skill);
		answers["skills.offer"] = (params: Record<string, unknown>) => {
			// The desk takes the first, then goes away.
			if (offered.size > 0) throw new Error(AWAY);
			offered.add(String(params["name"]));
			return null;
		};
		await render(<SkillsSection />);
		const offer = (name: string) => field(`input[aria-label="Offer ${name} to teammates"]`);
		expect([offer("alpha").checked, offer("beta").checked, offer("gamma").checked]).toEqual([false, false, false]);
		await act(async () => [...container.querySelectorAll("button")].find((node) => node.textContent === "Make all available")!.click());
		await settle();
		expect(sent("skills.offer").map((call) => call.params["name"])).toEqual(["alpha", "beta"]);
		expect([offer("alpha").checked, offer("beta").checked, offer("gamma").checked]).toEqual([true, false, false]);
		expect(field(".refusal-message").textContent).toBe("Couldn't offer skills");
	});
});
