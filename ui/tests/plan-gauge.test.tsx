import { afterEach, beforeEach, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import type { Root } from "react-dom/client";
import type { PlanUsage } from "../src/generated/contract";
import { installDom } from "./dom";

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

const hour = 3_600_000;
/** Two of five hours gone at 9%; three of seven days gone at 39%. */
const plan = (five: number, week: number): PlanUsage => ({
	at: Date.now(),
	plan: "Max",
	windows: [
		{ kind: "five_hour", usedPercent: five, status: "allowed", windowMinutes: 300, resetsAt: Date.now() + 3 * hour },
		{ kind: "seven_day", usedPercent: week, status: "allowed", windowMinutes: 10_080, resetsAt: Date.now() + 4 * 24 * hour },
	],
});

async function gauge(reading: PlanUsage | undefined, onOpen?: () => void) {
	const { PlanGauge } = await import("../src/components/PlanGauge");
	await act(async () => {
		root.render(<PlanGauge plan={reading} agent="Claude Code" mark={null} onOpen={onOpen} />);
	});
	return container.querySelector<HTMLButtonElement>("button.plan-bar-key");
}

/** The plan open in place at the foot, above the bar: never a card over the menu. */
const card = () => container.querySelector<HTMLElement>(".plan-foot .plan-open");
/** What the menu's foot says: its share, and how full its bar is. */
const bar = (button: HTMLElement) => [button.querySelector(".plan-bar-share")?.textContent, button.querySelector<HTMLElement>(".plan-bar-fill")?.style.width];

test("the gauge is there only while the login has a plan reading", async () => {
	expect(await gauge(undefined)).toBeNull();
	expect(await gauge({ at: 1, windows: [] })).toBeNull();
	expect(await gauge(plan(9, 39))).not.toBeNull();
});

test("at the menu's foot it is Plan and one bar, as full as the most used window, its share beside it", async () => {
	const button = (await gauge(plan(9, 39)))!;
	expect(button.querySelector(".plan-bar-word")?.textContent).toBe("Plan");
	expect(bar(button)).toEqual(["39%", "39%"]);
	expect(button.getAttribute("aria-label")).toBe("Plan usage: 5h 9%, weekly 39%");
	expect(button.dataset["near"]).toBeUndefined();
	expect(bar((await gauge(plan(60, 39)))!)).toEqual(["60%", "60%"]);
	const one = (await gauge({ at: 1, windows: [{ kind: "five_hour", usedPercent: 0, status: "allowed" }] }))!;
	expect(bar(one)).toEqual(["0%", "0%"]);
});

test("the gauge turns amber when any window is 80% used or warned", async () => {
	expect((await gauge(plan(80, 39)))!.dataset["near"]).toBe("true");
	expect((await gauge(plan(79, 39)))!.dataset["near"]).toBeUndefined();
	const warned = plan(20, 30);
	warned.windows[1] = { ...warned.windows[1]!, status: "warning" };
	expect((await gauge(warned))!.dataset["near"]).toBe("true");
});

test("a press opens the plan in place above the bar: the agent and plan, each window's line and its runway; hovering opens nothing", async () => {
	let opened = 0;
	const button = (await gauge(plan(9, 39), () => opened++))!;
	expect(card()).toBeNull();
	await act(async () => button.dispatchEvent(new window.MouseEvent("mouseover", { bubbles: true })));
	await act(async () => button.focus());
	expect(card()).toBeNull();
	expect(opened).toBe(0);
	await act(async () => button.click());
	expect(opened).toBe(1);
	const shown = card()!;
	// In the foot itself, before the bar, and nothing is drawn outside it.
	expect(shown.nextElementSibling).toBe(button);
	expect(document.querySelector(".plan-card")).toBeNull();
	expect(button.getAttribute("aria-expanded")).toBe("true");
	expect(button.getAttribute("aria-controls")).toBe(shown.id);
	expect(shown.querySelector(".model-head-name")?.textContent).toBe("Claude Code");
	expect(shown.querySelector(".model-head-kind")?.textContent).toBe("Max subscription");
	const lines = [...shown.querySelectorAll<HTMLElement>(".plan-row")];
	expect(lines.map((line) => [line.querySelector(".plan-name")?.textContent, line.querySelector(".plan-use")?.textContent])).toEqual([
		["5h", "9%"],
		["Weekly", "39%"],
	]);
	// Two of five hours gone: the pace tick at 40%.
	expect(Number.parseFloat(lines[0]!.querySelector<HTMLElement>(".plan-tick")!.style.left)).toBeCloseTo(40, 0);
	const notes = [...shown.querySelectorAll(".plan-runway")].map((line) => line.textContent);
	expect(notes.length).toBe(2);
	for (const note of notes) expect(note).toMatch(/^Resets .+ · Runway: lasts past the reset$/);
});

test("it stays open through a press elsewhere, closes on a second press or Escape, and is drawn as it was left", async () => {
	let opened = 0;
	const button = (await gauge(plan(9, 39), () => opened++))!;
	await act(async () => button.click());
	await act(async () => document.body.dispatchEvent(new window.MouseEvent("mousedown", { bubbles: true })));
	expect(card()).not.toBeNull();
	// Left open, the next menu that draws it shows it open and reads the plan again.
	await act(async () => root.unmount());
	const { createRoot } = await import("react-dom/client");
	root = createRoot(container);
	const again = (await gauge(plan(9, 39), () => opened++))!;
	expect(card()).not.toBeNull();
	expect(opened).toBe(2);
	await act(async () => again.dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
	expect(card()).toBeNull();
	await act(async () => again.click());
	expect(card()).not.toBeNull();
	await act(async () => again.click());
	expect(card()).toBeNull();
	expect(again.getAttribute("aria-expanded")).toBe("false");
});

test("a model's own window the plan names has a line whenever it is read, long before it nears its limit", async () => {
	const week = Date.now() + 6 * 24 * hour;
	const button = (await gauge({
		at: 1,
		plan: "Max",
		windows: [
			{ kind: "five_hour", usedPercent: 12, status: "allowed", windowMinutes: 300, resetsAt: Date.now() + 2 * hour },
			{ kind: "seven_day", usedPercent: 22, status: "allowed", windowMinutes: 10_080, resetsAt: week },
			{ kind: "seven_day_fable", label: "Weekly · Fable", usedPercent: 31, status: "allowed", windowMinutes: 10_080, resetsAt: week },
			// One the plan does not name, and far from its limit, has no line.
			{ kind: "seven_day_sonnet", usedPercent: 4, status: "allowed", windowMinutes: 10_080, resetsAt: week },
		],
	}))!;
	await act(async () => button.click());
	const lines = [...card()!.querySelectorAll<HTMLElement>(".plan-row")];
	expect(lines.map((line) => [line.querySelector(".plan-name")?.textContent, line.querySelector(".plan-use")?.textContent])).toEqual([
		["5h", "12%"],
		["Weekly", "22%"],
		["Fable", "31%"],
	]);
});

test("each name stays on one line in a column as wide as the longest, a long one shortened and whole on hover, in the order the reading has them", async () => {
	const week = Date.now() + 6 * 24 * hour;
	const button = (await gauge({
		at: 1,
		plan: "Max",
		windows: [
			{ kind: "five_hour", usedPercent: 12, status: "allowed", windowMinutes: 300, resetsAt: Date.now() + 2 * hour },
			{ kind: "seven_day", usedPercent: 17, status: "allowed", windowMinutes: 10_080, resetsAt: week },
			{ kind: "seven_day_fable", label: "Weekly · Fable", status: "limited", windowMinutes: 10_080, resetsAt: week },
			{ kind: "seven_day_priority_burst", usedPercent: 85, status: "warning", windowMinutes: 10_080, resetsAt: week },
			{ kind: "overage", usedPercent: 92, status: "warning", resetsAt: week },
		],
	}))!;
	await act(async () => button.click());
	const shown = card()!;
	const names = [...shown.querySelectorAll<HTMLElement>(".plan-name")];
	expect(names.map((name) => [name.textContent, name.title])).toEqual([
		["5h", ""],
		["Weekly", ""],
		["Fable", ""],
		["Priority…", "Priority burst"],
		["Extra", ""],
	]);
	expect(shown.querySelector<HTMLElement>(".plan-rows")!.style.getPropertyValue("--plan-name")).toBe("9ch");
	// Extra usage is money past the plan: its share of the cap and its
	// reset, no pace tick and no runway.
	const extra = shown.querySelectorAll<HTMLElement>(".plan-window")[4]!;
	expect(extra.querySelector(".plan-use")?.textContent).toBe("92%");
	expect(extra.querySelector(".plan-tick")).toBeNull();
	expect(extra.querySelector(".plan-runway")?.textContent).toMatch(/^Resets [^·]+$/);
});

test("a window whose reset has passed since it was read keeps its line with no figure, and the gauge does not count it", async () => {
	const reading = plan(100, 39);
	reading.windows[0] = { ...reading.windows[0]!, status: "limited", resetsAt: Date.now() - hour };
	const button = (await gauge(reading))!;
	expect(bar(button)).toEqual(["39%", "39%"]);
	expect(button.getAttribute("aria-label")).toBe("Plan usage: 5h reset, weekly 39%");
	expect(button.dataset["near"]).toBeUndefined();
	await act(async () => button.click());
	const five = card()!.querySelectorAll<HTMLElement>(".plan-window")[0]!;
	expect(five.dataset["status"]).toBe("allowed");
	expect(five.querySelector(".plan-name")?.textContent).toBe("5h");
	expect(five.querySelector(".plan-use")?.textContent).toBe("–");
	expect(five.querySelector(".plan-tick")).toBeNull();
	expect(five.querySelector(".plan-runway")?.textContent).toBe("Reset");
});

test("the gauge draws again when a window's reset passes", async () => {
	const reading = plan(60, 39);
	reading.windows[0] = { ...reading.windows[0]!, resetsAt: Date.now() + 50 };
	const button = (await gauge(reading))!;
	expect(bar(button)[0]).toBe("60%");
	await act(async () => new Promise((resolve) => setTimeout(resolve, 1_200)));
	expect(bar(button)[0]).toBe("39%");
});

test("a line's name never wraps onto its neighbours, and the open plan grows with its lines rather than scrolling the last under an edge", () => {
	const css = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
	const rule = (selector: string) => css.match(new RegExp(`\\n\\t${selector.replace(/\./g, "\\.")} \\{([^}]*)\\}`))?.[1] ?? "";
	expect(rule(".plan-row")).toMatch(/grid-template-columns:\s*var\(--plan-name\) 1fr/);
	expect(rule(".plan-row")).toMatch(/height:\s*18px/);
	const name = rule(".plan-name");
	expect(name).toMatch(/white-space:\s*nowrap/);
	expect(name).toMatch(/overflow:\s*hidden/);
	expect(name).toMatch(/text-overflow:\s*ellipsis/);
	// Open in place it is as tall as its lines: no card, so no cap to scroll under.
	expect(css).not.toContain(".plan-card");
	expect(rule(".plan-open")).not.toMatch(/max-height|overflow/);
});
