import { afterEach, beforeEach, expect, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { ConfigChoice } from "../src/generated/contract";
import { installDom } from "./dom";

// The agent in use, a page of the conversation's menu (owner's answer 3,
// 2026-12-08): the agent as its title with Back to the list of agents, a
// quiet state line, the effort a slider beside the models, Fast on two
// lines, Hotline Agent's models under each account, and Change agent after them.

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
				onAgents={() => {
					calls.push("agents");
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

test("the page is the agent with Back to the menu, a state line, the effort as a slider, and its models under each account", async () => {
	const calls = await page();
	expect(shown().getAttribute("aria-label")).toBe("Hotline Agent");
	// Back is the page's own name and goes to the menu: no breadcrumb to the list of agents (owner, 2026-12-09).
	expect(back().textContent).toBe("Hotline Agent");
	expect(back().getAttribute("aria-label")).toBe("Back to the menu");
	expect(shown().querySelector(".band .menu-crumbs, .band .menu-back-crumb")).toBeNull();
	expect(stateLine()).toBe("In use · subscription");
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
	// Change agent at the foot is the one way to the list of agents (owner, 2026-12-09).
	expect(shown().querySelectorAll(".model-change").length).toBe(1);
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

test("Change agent is pinned under the models, a floating key in full ink with the Agent row's mark: the one way to the list of agents", async () => {
	const calls = await page({ choices: [], backendId: "claude-acp", modelId: "opus", agents: [{ id: "claude-acp", name: "Claude Code", choices: claudeModels }] });
	// Pinned: under the scroller, never in it (owner, 2026-12-09).
	expect(shown().querySelector(".menu-scroll .model-change")).toBeNull();
	const foot = shown().querySelector(":scope > .menu-foot.model-change-foot")!;
	expect(shown().querySelector(".menu-scroll")!.compareDocumentPosition(foot) & window.Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
	// Floating: no hairline over it (owner, 2026-12-09).
	expect(foot.querySelector("hr")).toBeNull();
	const row = foot.querySelector<HTMLButtonElement>("button.menu-row.model-change")!;
	expect(row.textContent).toBe("Change agent");
	// Prominent: a mark in the icon column, a chevron, and not in the quiet ink.
	expect(row.querySelector(".menu-row-icon svg")).not.toBeNull();
	expect(row.querySelector(".model-page-chevron")).not.toBeNull();
	expect(row.hasAttribute("data-quiet")).toBe(false);
	await act(async () => row.click());
	expect(calls).toEqual(["agents"]);
	// Under More models the page is that list alone.
	const many = Array.from({ length: 40 }, (_, at) => choice(`anthropic#work/m${at}`, `Model ${at}`, "Anthropic", work));
	await page({ choices: many, modelId: "anthropic#work/m0" });
	await act(async () => shown().querySelector<HTMLButtonElement>(".model-more")!.click());
	expect(shown().querySelector(".model-change")).toBeNull();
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

test("on a harness the title is the agent; six levels are named short under the slider, Default as Auto which Claude decides", async () => {
	await claudePage("xhigh", async () => null);
	expect(shown().querySelector(".band .menu-back-title")?.textContent).toBe("Claude Code");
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

test("the line under the agent in use comes in parts: Fast gives way first, then the context size the agent offers", async () => {
	const { modelWords } = await import("../src/components/ModelPicker");
	const xhigh = { value: "xhigh", choices: levels(["low", "xhigh"]) };
	const context = { value: "1m", choices: [{ id: "300k", name: "300K" }, { id: "1m", name: "1M" }] };
	const { parts } = modelWords({ choices: [], modelId: "opus", backendId: "claude-acp", agents: [{ id: "claude-acp", name: "Claude Code", choices: claudeModels }], effort: xhigh, fast: { on: true, hint: "" }, context, onModel: () => {}, onEffort: () => {} });
	expect(parts).toEqual([{ text: "Opus 5.5" }, { text: " (1M)", shed: 2 }, { text: " · Xhigh" }, { text: " · Fast", shed: 1 }]);
});
