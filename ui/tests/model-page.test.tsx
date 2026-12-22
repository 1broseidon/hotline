import { afterEach, beforeEach, expect, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { ConfigChoice } from "../src/generated/contract";
import { installDom } from "./dom";

// The agent in use on the menu's one Agent page (owner, 2026-12-09): Agent
// as its title with Back to the menu, a quiet state line, the effort a
// slider beside the models, Fast on two lines, and Hotline Agent's models
// under each account. The strip over it is AgentSwitcher's
// (agent-switcher.test.tsx).

let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

beforeEach(async () => {
	({ teardown } = installDom({ ResizeObserver: NoResize, requestAnimationFrame: () => 0, cancelAnimationFrame: () => {} }));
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

const account = (id: string, label: string, shared: boolean, kind: "api_key" | "oauth" = "api_key") => ({ id, label, kind, shared });
const choice = (id: string, name: string, group: string, held: ReturnType<typeof account>): ConfigChoice => ({ id, name, group, account: held });

const work = account("work", "Work", true, "oauth");
const personal = account("personal", "Personal", true);
const openai = account("oai", "OpenAI", false);
const choices: ConfigChoice[] = [
	choice("anthropic#work/claude-haiku", "Claude Haiku", "Anthropic", work),
	choice("anthropic#work/claude-opus", "Claude Opus", "Anthropic", work),
	choice("anthropic#personal/claude-haiku", "Claude Haiku", "Anthropic", personal),
	choice("anthropic#personal/claude-opus", "Claude Opus", "Anthropic", personal),
	choice("openai/gpt-6", "GPT-6", "OpenAI", openai),
];
const efforts: ConfigChoice[] = ["low", "medium", "high", "max"].map((id) => ({ id, name: id[0]!.toUpperCase() + id.slice(1) }));
const levels = (ids: string[]): ConfigChoice[] => ids.map((id) => ({ id, name: id === "default" ? "Default" : id === "xhigh" ? "Extra high" : id[0]!.toUpperCase() + id.slice(1) }));

type Props = Parameters<typeof import("../src/components/ModelPicker").ModelPage>[0];

async function page(props: Partial<Props> = {}) {
	const { ModelPage } = await import("../src/components/ModelPicker");
	const calls: string[] = [];
	await act(async () => {
		root.render(
			<ModelPage
				choices={choices}
				modelId="anthropic#work/claude-haiku"
				effort={{ value: "medium", choices: efforts }}
				onModel={(id) => {
					calls.push(`model:${id}`);
				}}
				onEffort={(value) => {
					calls.push(`effort:${value}`);
				}}
				onAddAccount={() => {
					calls.push("add");
				}}
				onBack={() => {
					calls.push("back");
				}}
				{...props}
			/>,
		);
	});
	return calls;
}

const shown = () => container.querySelector<HTMLElement>("section.model-page")!;
const models = () => [...shown().querySelectorAll<HTMLButtonElement>('.model-page-row[role="radio"]')];
const names = (rows: HTMLElement[]) => rows.map((row) => row.querySelector(".model-page-name")?.textContent);
const stops = () => [...shown().querySelectorAll<HTMLButtonElement>(".effort-stops button")];
const slider = () => shown().querySelector<HTMLInputElement>('input[type="range"][aria-label="Effort"]');
const back = () => shown().querySelector<HTMLButtonElement>(".band .menu-back")!;
const stateLine = () => shown().querySelector(".state-line")?.textContent;
const groupLabels = () => [...shown().querySelectorAll(".menu-scroll .menu-label")].map((one) => one.textContent);

test("one row per account: a provider with two names each, a provider with one is its name", async () => {
	const { accountRows } = await import("../src/components/ModelPicker");
	expect(accountRows(choices).map((row) => [row.name, row.detail, row.choices.length])).toEqual([
		["Anthropic · Work", "subscription", 2],
		["Anthropic · Personal", "API key", 2],
		["OpenAI", "API key", 1],
	]);
});

test("the page is Agent with Back to the menu, a state line, the effort as a slider, and its models under each account", async () => {
	const calls = await page();
	expect(shown().getAttribute("aria-label")).toBe("Agent");
	// Back is the page's own name and goes to the menu: no breadcrumb (owner, 2026-12-09).
	expect(back().textContent).toBe("Agent");
	expect(back().getAttribute("aria-label")).toBe("Back to the menu");
	expect(shown().querySelector(".band .menu-crumbs, .band .menu-back-crumb")).toBeNull();
	expect(stateLine()).toBe("In use · Subscription");
	// Effort is a slider, not tabs; model and effort stay together on the page.
	expect(shown().querySelector(".effort-tabs, [role='menuitemradio']")).toBeNull();
	expect(slider()?.value).toBe("1");
	expect(slider()?.getAttribute("aria-valuetext")).toBe("Medium");
	expect(stops().map((one) => [one.textContent, one.hasAttribute("data-on")])).toEqual([
		["Low", false],
		["Medium", true],
		["High", false],
		["Max", false],
	]);
	// Several accounts: each heads its own models, and the one in use is ticked among them all.
	expect(groupLabels()).toEqual(["Anthropic · Work", "Anthropic · Personal", "OpenAI"]);
	expect(names(models())).toEqual(["Claude Haiku", "Claude Opus", "Claude Haiku", "Claude Opus", "GPT-6"]);
	expect(models().map((model) => model.getAttribute("aria-checked"))).toEqual(["true", "false", "false", "false", "false"]);
	// The models not in use are in the explaining ink: the row carries no data-on.
	expect(models().map((model) => model.hasAttribute("data-on"))).toEqual([true, false, false, false, false]);
	// No Change agent: the strip at the top is the way to the other agents (owner, 2026-12-09).
	expect(shown().querySelector(".model-change")).toBeNull();
	await act(async () => back().click());
	expect(calls).toEqual(["back"]);
});

test("a model under another account of Hotline Agent is a model change, and Add an account opens Providers", async () => {
	const calls = await page();
	await act(async () => models()[3]!.click());
	expect(calls).toEqual(["model:anthropic#personal/claude-opus"]);
	await act(async () => shown().querySelector<HTMLButtonElement>(".model-add")!.click());
	expect(calls).toEqual(["model:anthropic#personal/claude-opus", "add"]);
	expect(shown().querySelector(".model-add")?.textContent).toBe("Add an account");
});

test("the plan names the account on the state line but its usage is not on the page: no meters here", async () => {
	const plan = { at: Date.now(), plan: "Max", windows: [{ kind: "seven_day", usedPercent: 38, resetsAt: Date.now() + 86_400_000, status: "allowed" }] } as import("../src/generated/contract").PlanUsage;
	await page({ choices: [], backendId: "claude-acp", modelId: "opus", agents: [{ id: "claude-acp", name: "Claude Code", choices: claudeModels }], plan });
	expect(stateLine()).toBe("In use · Max subscription");
	expect(shown().querySelector(".plan-foot, .plan-meter, [aria-label='Plan usage']")).toBeNull();
});

test("under More models the page is that list alone, its head and the effort hidden, titled for the agent when it has one list", async () => {
	const many = Array.from({ length: 40 }, (_, at) => ({ id: `m${at}`, name: `Model ${at}` }));
	await page({ choices: [], backendId: "claude-acp", modelId: "m0", agents: [{ id: "claude-acp", name: "Claude Code", choices: many }], head: <p className="head-probe">Head</p> });
	expect(shown().querySelector(".head-probe")?.closest("[hidden]")).toBeNull();
	await act(async () => shown().querySelector<HTMLButtonElement>(".model-more")!.click());
	expect(back().textContent).toBe("Claude Code");
	// Hidden, not gone: a sign-in under way in the head goes on.
	expect(shown().querySelector(".head-probe")?.closest("[hidden]")).not.toBeNull();
	expect(shown().querySelector(".model-page-fixed")?.hasAttribute("hidden")).toBe(true);
	expect(models().length).toBe(30);
});

test("choosing another model changes it and keeps the page; the model in use, chosen again, does nothing", async () => {
	const calls = await page();
	await act(async () => models()[1]!.click());
	expect(calls).toEqual(["model:anthropic#work/claude-opus"]);
	expect(shown()).not.toBeNull();
	await act(async () => models()[1]!.click());
	expect(calls).toEqual(["model:anthropic#work/claude-opus"]);
});

test("the slider sets the effort, from a stop or the slider itself, at once; the level in use sends nothing", async () => {
	const calls = await page();
	await act(async () => stops()[2]!.click());
	expect(calls).toEqual(["effort:high"]);
	expect(stops()[2]!.hasAttribute("data-on")).toBe(true);
	await act(async () => stops()[2]!.click());
	expect(calls).toEqual(["effort:high"]);
	const input = slider()!;
	await act(async () => {
		const set = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(input), "value")?.set;
		set?.call(input, "3");
		input.dispatchEvent(new window.Event("input", { bubbles: true }));
	});
	expect(calls).toEqual(["effort:high", "effort:max"]);
});

test("a model with one effort or none has no slider", async () => {
	await page({ modelId: "openai/gpt-6", effort: { value: "high", choices: [{ id: "high", name: "High" }] } });
	expect(stateLine()).toBe("In use · API key");
	expect(slider()).toBeNull();
	await page({ modelId: "openai/gpt-6", effort: null });
	expect(slider()).toBeNull();
});

// The test DOM lays nothing out, so the names' places are given here: the
// seven of Codex's at their real widths, equal gaps between them.
test("the knob stands over the middle of its level's name, on a whole pixel, at every level", async () => {
	const ids = ["low", "medium", "high", "xhigh", "max", "ultra", "persistent"];
	const widths = [22, 24, 25, 32, 23, 27, 56];
	const row = 348;
	const gap = (row - widths.reduce((sum, width) => sum + width, 0)) / (widths.length - 1);
	const places = widths.map((width, at) => ({ left: 100 + widths.slice(0, at).reduce((sum, one) => sum + one + gap, 0), width }));
	const proto = container.ownerDocument.defaultView!.HTMLElement.prototype;
	const real = proto.getBoundingClientRect;
	proto.getBoundingClientRect = function (this: HTMLElement) {
		if (this.matches(".effort-stops")) return { left: 100, width: row } as DOMRect;
		if (this.matches(".effort-stops button")) return places[[...this.parentElement!.children].indexOf(this)] as DOMRect;
		return real.call(this);
	};
	try {
		await page({ effort: { value: "low", choices: levels(ids) } });
		for (const [at, place] of places.entries()) {
			await act(async () => stops()[at]!.click());
			const px = (name: string) => Number.parseFloat(slider()!.style.getPropertyValue(name));
			// The range's own stop, an equal share of the travel, and the shift from it.
			const travel = row - px("--lead") - px("--tail");
			const knob = px("--lead") + (at / (ids.length - 1)) * travel + px("--shift");
			expect(knob).toBeCloseTo(Math.round(place.left + place.width / 2 - 100), 6);
			// The filled part of the track ends under the knob, half a knob in from the range's edge.
			expect(px("--lead") - 8 + px("--at")).toBeCloseTo(knob, 6);
		}
	} finally {
		proto.getBoundingClientRect = real;
	}
});

test("Escape on More models steps up to the page, before the menu hears it", async () => {
	const many = Array.from({ length: 40 }, (_, at) => choice(`anthropic#work/m${at}`, `Model ${at}`, "Anthropic", work));
	await page({ choices: many, modelId: "anthropic#work/m0" });
	await act(async () => shown().querySelector<HTMLButtonElement>(".model-more")!.click());
	expect(back().getAttribute("aria-label")).toBe("Back");
	let heard = 0;
	window.addEventListener("keydown", () => (heard += 1));
	await act(async () => shown().dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
	expect(back().getAttribute("aria-label")).toBe("Back to the menu");
	expect(heard).toBe(0);
});

test("an agent's models are all on the page up to thirty; only a longer list keeps its first ten, the one in use among them, with the rest under More models", async () => {
	const some = Array.from({ length: 12 }, (_, at) => choice(`anthropic#work/m${at}`, `Model ${at}`, "Anthropic", work));
	await page({ choices: some, modelId: "anthropic#work/m10" });
	expect(names(models())).toEqual(some.map((one) => one.name));
	expect(shown().querySelector(".model-more")).toBeNull();
	await act(async () => root.unmount());
	root = (await import("react-dom/client")).createRoot(container);

	const many = Array.from({ length: 40 }, (_, at) => choice(`anthropic#work/m${at}`, `Model ${at}`, "Anthropic", work));
	const calls = await page({ choices: many, modelId: "anthropic#work/m20" });
	expect(names(models())).toEqual(["Model 0", "Model 1", "Model 2", "Model 3", "Model 4", "Model 5", "Model 6", "Model 7", "Model 8", "Model 20"]);
	await act(async () => shown().querySelector<HTMLButtonElement>(".model-more")!.click());
	expect(names(models()).length).toBe(30);
	expect(names(models())[0]).toBe("Model 9");
	await act(async () => models()[29]!.click());
	expect(calls).toEqual(["model:anthropic#work/m39"]);
});

const claudeModels: ConfigChoice[] = [
	{ id: "opus", name: "Opus 5.5", efforts: levels(["default", "low", "medium", "high", "xhigh", "max"]), defaultEffort: "default" },
	{ id: "sonnet", name: "Sonnet 4.6", efforts: levels(["default", "low", "medium", "high", "max"]), defaultEffort: "default" },
	{ id: "haiku", name: "Haiku 4.5", efforts: [] },
];

async function claudePage(value: string, answer: () => Promise<string | null>, landsOn?: (id: string) => string | undefined) {
	const calls: string[] = [];
	await page({
		choices: [],
		backendId: "claude-acp",
		modelId: "opus",
		agents: [{ id: "claude-acp", name: "Claude Code", choices: claudeModels }],
		effort: { value, choices: claudeModels[0]!.efforts! },
		onModel: (id) => {
			calls.push(`model:${id}`);
			return answer();
		},
		onEffort: (level) => void calls.push(`effort:${level}`),
		...(landsOn !== undefined ? { landsOn } : {}),
	});
	return calls;
}

test("on a harness the title is still Agent; six levels are named short under the slider, Default as Auto which Claude decides", async () => {
	await claudePage("xhigh", async () => null);
	expect(shown().querySelector(".band .menu-back-title")?.textContent).toBe("Agent");
	expect(stateLine()).toBe("In use");
	expect(groupLabels()).toEqual([]);
	expect(shown().querySelector(".model-page-fixed .menu-label:last-child")?.textContent).toBe("Model");
	expect(stops().map((one) => one.textContent)).toEqual(["Auto", "Low", "Med", "High", "Xhigh", "Max"]);
	expect(stops()[0]!.title).toBe("Claude decides");
	expect(stops()[4]!.hasAttribute("data-on")).toBe(true);
	const { tabLabel } = await import("../src/components/ModelPicker");
	expect(tabLabel({ id: "default", name: "Default" }, "codex-acp")).toEqual({ label: "Auto", title: "The agent decides" });
});

test("a switch shows the new model's levels at once, dimmed with its check beating until the desk answers, and a refused switch goes back", async () => {
	let answer: (effort: string | null) => void = () => {};
	const calls = await claudePage(
		"xhigh",
		() =>
			new Promise((resolve) => {
				answer = resolve;
			}),
		(id) => (id === "sonnet" ? "high" : undefined),
	);
	await act(async () => models()[1]!.click());
	expect(calls).toEqual(["model:sonnet"]);
	expect(models()[1]!.getAttribute("aria-checked")).toBe("true");
	expect(models()[1]!.getAttribute("aria-busy")).toBe("true");
	expect(stops().map((one) => one.textContent)).toEqual(["Auto", "Low", "Med", "High", "Max"]);
	expect(stops().find((one) => one.hasAttribute("data-on"))?.textContent).toBe("High");
	expect(shown().querySelector<HTMLElement>(".effort-slider")?.dataset["busy"]).toBe("true");
	await act(async () => stops()[1]!.click());
	expect(calls).toEqual(["model:sonnet"]);
	await act(async () => answer("medium"));
	expect(shown().querySelector<HTMLElement>(".effort-slider")?.dataset["busy"]).toBeUndefined();
	expect(stops().find((one) => one.hasAttribute("data-on"))?.textContent).toBe("Med");

	let refuse: (error: Error) => void = () => {};
	await claudePage("high", () => new Promise((_, reject) => (refuse = reject)));
	await act(async () => models()[2]!.click());
	expect(slider()).toBeNull();
	await act(async () => refuse(new Error("no")));
	expect(models()[0]!.getAttribute("aria-checked")).toBe("true");
	expect(stops()).toHaveLength(6);
});

test("fast mode is a switch that flips at once, and a context the agent offers is a row of sizes", async () => {
	const calls: string[] = [];
	await page({
		fast: { on: false, hint: "Costs more" },
		onFast: (on) => void calls.push(`fast:${on}`),
		context: { value: "300k", choices: [{ id: "300k", name: "300K" }, { id: "1m", name: "1M" }] },
		onContext: (value) => void calls.push(`context:${value}`),
	});
	const fast = shown().querySelector<HTMLButtonElement>('[role="switch"]')!;
	// Two lines: what it is over what it costs; its bolt grey until it is on.
	expect(fast.querySelector(".model-page-name")?.textContent).toBe("Fast");
	expect(fast.querySelector(".menu-row-under")?.textContent).toBe("Costs more");
	expect(fast.hasAttribute("data-on")).toBe(false);
	await act(async () => fast.click());
	expect(fast.getAttribute("aria-checked")).toBe("true");
	expect(fast.hasAttribute("data-on")).toBe(true);
	const sizes = () => [...shown().querySelectorAll<HTMLButtonElement>('fieldset[aria-label="Context"] [role="radio"]')];
	await act(async () => sizes()[1]!.click());
	expect(sizes().map((one) => one.getAttribute("aria-checked"))).toEqual(["false", "true"]);
	await act(async () => sizes()[1]!.click());
	expect(calls).toEqual(["fast:true", "context:1m"]);
});

test("what runs the teammate, in the Model row's words: the model, its effort short, and Fast", async () => {
	const { modelWords } = await import("../src/components/ModelPicker");
	expect(modelWords({ choices, modelId: "anthropic#work/claude-haiku", effort: { value: "medium", choices: efforts }, onModel: () => {}, onEffort: () => {} }).line).toBe("Claude Haiku · Medium");
	// A model on an account that is gone keeps its name.
	expect(modelWords({ choices, modelId: "anthropic#gone/claude-opus", effort: null, onModel: () => {}, onEffort: () => {} }).line).toBe("Claude Opus");
	const xhigh = { value: "xhigh", choices: levels(["low", "xhigh"]) };
	expect(modelWords({ choices, modelId: "grok-4.7", backendId: "grok-build", effort: xhigh, fast: { on: true, hint: "" }, onModel: () => {}, onEffort: () => {} }).line).toBe("grok-4.7 · Xhigh · Fast");
	const auto = { value: "default", choices: levels(["default", "low"]) };
	expect(modelWords({ choices: [], modelId: "opus", backendId: "claude-acp", agents: [{ id: "claude-acp", name: "Claude Code", choices: claudeModels }], effort: auto, onModel: () => {}, onEffort: () => {} }).line).toBe("Opus 5.5 · Auto");
});
