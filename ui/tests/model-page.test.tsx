import { afterEach, beforeEach, expect, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { ConfigChoice } from "../src/generated/contract";
import { installDom } from "./dom";

// The Model page of the conversation's menu (owner's answer 5, 2026-11-29):
// what the band's model pill held, at the menu's width with Back, the effort
// a slider beside the models, and More models and Change agent as levels of
// the page.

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
const changeAgent = () => shown().querySelector<HTMLButtonElement>(".model-change")!;
const back = () => shown().querySelector<HTMLButtonElement>(".band .menu-back")!;
const agentRows = () => [...shown().querySelectorAll<HTMLButtonElement>(".model-account")];

test("one row per account: a provider with two names each, a provider with one is its name", async () => {
	const { accountRows } = await import("../src/components/ModelPicker");
	expect(accountRows(choices).map((row) => [row.name, row.detail, row.choices.length])).toEqual([
		["Anthropic · Work", "subscription", 2],
		["Anthropic · Personal", "API key", 2],
		["OpenAI", "API key", 1],
	]);
});

test("the page has a screen's header with Back to the menu, then the account, the effort as a slider, and the agent's models", async () => {
	const calls = await page();
	expect(shown().getAttribute("aria-label")).toBe("Model");
	expect(back().textContent).toBe("Model");
	expect(back().getAttribute("aria-label")).toBe("Back to the menu");
	expect(shown().querySelector(".model-head-name")?.textContent).toBe("Anthropic · Work");
	expect(shown().querySelector(".model-head-kind")?.textContent).toBe("subscription");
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
	expect(names(models())).toEqual(["Claude Haiku", "Claude Opus"]);
	expect(models().map((model) => model.getAttribute("aria-checked"))).toEqual(["true", "false"]);
	// Pinned at the page's foot with its words whole; with only accounts to change to, no marks and no list of names.
	expect(changeAgent().closest(".model-foot")).not.toBeNull();
	expect(changeAgent().querySelector(".model-page-name")?.textContent).toBe("Change agent");
	expect(changeAgent().querySelector(".model-page-hint, .model-change-marks")).toBeNull();
	await act(async () => back().click());
	expect(calls).toEqual(["back"]);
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
	expect(shown().querySelector(".model-head-name")?.textContent).toBe("OpenAI");
	expect(slider()).toBeNull();
	await page({ modelId: "openai/gpt-6", effort: null });
	expect(slider()).toBeNull();
});

test("Change agent is a level of the page: the other accounts, an account's models, Add an account, and Back up a level", async () => {
	const calls = await page();
	await act(async () => changeAgent().click());
	expect(shown().getAttribute("aria-label")).toBe("Change agent");
	expect(back().getAttribute("aria-label")).toBe("Back");
	expect([...shown().querySelectorAll(".menu-label")].map((one) => one.textContent)).toEqual(["API"]);
	expect(names(agentRows())).toEqual(["Anthropic · Personal", "OpenAI"]);
	await act(async () => agentRows()[0]!.click());
	expect(shown().getAttribute("aria-label")).toBe("Anthropic · Personal");
	expect(names(models())).toEqual(["Claude Haiku", "Claude Opus"]);
	await act(async () => back().click());
	expect(shown().getAttribute("aria-label")).toBe("Change agent");
	await act(async () => shown().querySelector<HTMLButtonElement>(".model-add")!.click());
	expect(calls).toEqual(["add"]);
	await act(async () => agentRows()[0]!.click());
	await act(async () => models()[1]!.click());
	// Under the account in use's agent a model is a model change, and the page comes back to its main level.
	expect(calls).toEqual(["add", "model:anthropic#personal/claude-opus"]);
	expect(shown().getAttribute("aria-label")).toBe("Model");
});

test("Escape on a level of the page steps up to the page, before the menu hears it", async () => {
	await page();
	await act(async () => changeAgent().click());
	let heard = 0;
	window.addEventListener("keydown", () => (heard += 1));
	await act(async () => shown().dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
	expect(shown().getAttribute("aria-label")).toBe("Model");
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

const agents = [
	{ id: "hotline", name: "Hotline Agent", choices: [] },
	{ id: "claude-acp", name: "Claude Code", choices: [] as ConfigChoice[] },
	{ id: "codex-acp", name: "Codex", choices: [{ id: "gpt-6", name: "GPT-6" }] as ConfigChoice[] },
	{ id: "grok-build", name: "Grok Build", unavailable: "Not signed in.", choices: [] },
	{ id: "amp", name: "Amp", choices: [] },
	{ id: "corust", name: "Corust Agent", unavailable: "Not installed.", choices: [] },
];

test("Change agent lists API then Agents: one not ready is said and does not open, one with no list is picked by its row, others share a row", async () => {
	const moves: string[] = [];
	await page({ agents, onAgent: (backend, model) => void moves.push(`${backend}:${model ?? "own"}`) });
	// The marks of the agents that are ready, each maker once: Claude Code's and Codex's, not Grok Build's (not signed in).
	expect(changeAgent().querySelector(".model-page-hint")).toBeNull();
	expect(changeAgent().querySelectorAll(".model-change-marks > .mark").length).toBe(2);
	await act(async () => changeAgent().click());
	expect([...shown().querySelectorAll(".menu-label")].map((one) => one.textContent)).toEqual(["API", "Agents"]);
	expect(names(agentRows())).toEqual(["Anthropic · Personal", "OpenAI", "Claude Code", "Codex", "Grok Build", "Other agents"]);
	const cursor = agentRows()[4]!;
	expect(cursor.getAttribute("aria-disabled")).toBe("true");
	expect(cursor.title).toBe("Not signed in.");
	await act(async () => cursor.click());
	expect(shown().getAttribute("aria-label")).toBe("Change agent");
	await act(async () => agentRows()[3]!.click());
	await act(async () => models()[0]!.click());
	expect(moves).toEqual(["codex-acp:gpt-6"]);
	await act(async () => changeAgent().click());
	await act(async () => agentRows()[2]!.click());
	expect(moves).toEqual(["codex-acp:gpt-6", "claude-acp:own"]);
	await act(async () => changeAgent().click());
	await act(async () => agentRows()[5]!.click());
	expect(names(models())).toEqual(["Amp"]);
	await act(async () => models()[0]!.click());
	expect(moves).toEqual(["codex-acp:gpt-6", "claude-acp:own", "amp:own"]);
});

test("an agent that wants its sign-in says Sign in on its row and its row moves the teammate there", async () => {
	const moves: string[] = [];
	await page({
		agents: [{ id: "grok-build", name: "Grok Build", signIn: true, choices: [{ id: "auto", name: "Auto" }] }],
		onAgent: (backend, model) => void moves.push(`${backend}:${model ?? "own"}`),
	});
	await act(async () => changeAgent().click());
	const cursor = agentRows()[2]!;
	expect(cursor.querySelector(".model-page-signin")?.textContent).toBe("Sign in");
	expect(cursor.title).toBe("Opens its sign-in");
	await act(async () => cursor.click());
	expect(moves).toEqual(["grok-build:own"]);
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
		onAgent: () => {},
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

test("on a harness the head is the agent; six levels are named short under the slider, Default as Auto which Claude decides", async () => {
	await claudePage("xhigh", async () => null);
	expect(shown().querySelector(".model-head-name")?.textContent).toBe("Claude Code");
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
	expect(fast.textContent).toBe("FastCosts more");
	await act(async () => fast.click());
	expect(fast.getAttribute("aria-checked")).toBe("true");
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
