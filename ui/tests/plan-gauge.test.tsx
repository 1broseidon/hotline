import { afterEach, beforeEach, expect, test, vi } from "bun:test";
import { readFileSync } from "node:fs";
import type { Root } from "react-dom/client";
import type { PlanUsage, PlanWindow } from "../src/generated/contract";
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
	vi.useRealTimers();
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
		root.render(<PlanGauge plan={reading} onOpen={onOpen} />);
	});
	return [...container.querySelectorAll<HTMLElement>(".plan-foot .plan-meter")];
}

/** What each meter says: its name, its share, how full its bar is, and whether it is amber. */
const said = (meters: HTMLElement[]) =>
	meters.map((meter) => [
		meter.querySelector(".plan-meter-name")?.textContent,
		meter.querySelector(".plan-meter-share")?.textContent,
		meter.querySelector<HTMLElement>(".plan-bar-fill")?.style.width,
		meter.dataset["near"] === "true",
	]);

test("the meters are there only while the login has a plan reading", async () => {
	expect(await gauge(undefined)).toEqual([]);
	expect(container.querySelector(".plan-foot")).toBeNull();
	expect((await gauge(plan(9, 39))).length).toBe(2);
});

/** The rows as laid out: each group's meters by name, with how wide each is. */
const rows = () =>
	[...container.querySelectorAll<HTMLElement>(".plan-foot .plan-meters")].map((group) => [
		group.dataset["rows"],
		[...group.querySelectorAll<HTMLElement>(".plan-meter")].map((meter) => `${meter.querySelector(".plan-meter-name")?.textContent} ${meter.dataset["span"]}`),
	]);
const resets = () => [...container.querySelectorAll<HTMLElement>(".plan-meter")].map((meter) => meter.querySelector(".plan-meter-reset")?.textContent ?? null);
const week = (extra: Partial<PlanWindow> = {}): PlanWindow => ({ kind: "seven_day", usedPercent: 22, status: "allowed", windowMinutes: 10_080, resetsAt: Date.now() + 3 * 24 * hour, ...extra });
const five = (extra: Partial<PlanWindow> = {}): PlanWindow => ({ kind: "five_hour", usedPercent: 4, status: "allowed", windowMinutes: 300, resetsAt: Date.now() + 2 * hour, ...extra });

test("one week alone is one full-width row with when it resets, and nothing is pressed", async () => {
	let read = 0;
	const meters = await gauge({ at: 1, plan: "Pro", windows: [week()] }, () => read++);
	expect(rows()).toEqual([["long", ["Week full"]]]);
	expect(said(meters)).toEqual([["Week", "22%", "22%", false]]);
	expect(resets()[0]).toMatch(/^resets \w+ \d/);
	expect(meters[0]!.getAttribute("aria-label")).toMatch(/^Week: 22%, resets /);
	// Nothing to open: no card, no head naming the agent, no runway, no shared line.
	expect(container.querySelector(".model-head, .plan-runway, .plan-tick, .plan-told, .plan-foot button")).toBeNull();
	expect(read).toBe(1);
});

test("the 5-hour window is always there, at any share, full width on top, with the week under it", async () => {
	await gauge(plan(0, 39));
	expect(rows()).toEqual([
		["short", ["5h full"]],
		["long", ["Week full"]],
	]);
	// Only a long window's row says when it resets.
	expect(resets()[0]).toBeNull();
	expect(resets()[1]).not.toBeNull();
});

test("Claude Code: 5h on top, then the week and Fable's week each on a row of their own with their own reset", async () => {
	const sonnet: PlanWindow = { kind: "seven_day_sonnet", usedPercent: 4, status: "allowed", windowMinutes: 10_080, resetsAt: Date.now() + 6 * 24 * hour };
	await gauge({
		at: 1,
		plan: "Max",
		windows: [five({ usedPercent: 12 }), week(), { kind: "seven_day_fable", label: "Weekly · Fable", usedPercent: 38, status: "allowed", windowMinutes: 10_080, resetsAt: Date.now() + 8 * 24 * hour }, sonnet],
	});
	// A window the plan does not name, far from its limit, has no meter.
	expect(rows()).toEqual([
		["short", ["5h full"]],
		["long", ["Week full", "Week · Fable full"]],
	]);
	const [, mine, fable] = resets();
	expect(mine).toMatch(/^resets \w+ \d/);
	expect(fable).toMatch(/^resets \w+ \d+$/);
	expect(mine).not.toBe(fable);
});

test("Antigravity: two pools' 5-hour windows side by side, then each pool's week on its own row, the main pool first", async () => {
	await gauge({
		at: 1,
		plan: "Google AI Ultra",
		windows: [
			five({ usedPercent: 0 }),
			week({ usedPercent: 14 }),
			{ kind: "seven_day_claude_gpt", label: "Claude/GPT week", usedPercent: 0, status: "allowed", windowMinutes: 10_080, resetsAt: Date.now() + 5 * 24 * hour },
			{ kind: "five_hour_claude_gpt", label: "Claude/GPT 5h", usedPercent: 0, status: "allowed", windowMinutes: 300 },
		],
	});
	expect(rows()).toEqual([
		["short", ["5h half", "Claude/GPT 5h half"]],
		["long", ["Week full", "Claude/GPT week full"]],
	]);
});

test("a pool's main windows are named by the pool when the reading names it", async () => {
	await gauge({
		at: 1,
		windows: [five({ label: "Gemini 5h" }), week({ label: "Gemini week" }), { kind: "five_hour_claude_gpt", label: "Claude/GPT 5h", usedPercent: 0, status: "allowed", windowMinutes: 300 }],
	});
	expect(rows()).toEqual([
		["short", ["Gemini 5h half", "Claude/GPT 5h half"]],
		["long", ["Gemini week full"]],
	]);
});

test("Antigravity as the desk reads agy usage: Gemini 5h beside Claude/GPT 5h, then each pool's week", async () => {
	// The windows in the order and shape agy_usage.rs gives two groups: the main pool's kinds stay the plan's, named by the pool.
	const meters = await gauge({
		at: 1,
		windows: [
			{ kind: "five_hour", label: "Gemini 5h", usedPercent: 100, status: "limited", windowMinutes: 300, resetsAt: Date.now() + 2 * hour },
			{ kind: "seven_day", label: "Gemini week", usedPercent: 56.7, status: "allowed", windowMinutes: 10_080, resetsAt: Date.now() + 5 * 24 * hour },
			{ kind: "seven_day_claude_gpt", label: "Claude/GPT week", usedPercent: 0, status: "allowed", windowMinutes: 10_080, resetsAt: Date.now() + 6 * 24 * hour },
			{ kind: "five_hour_claude_gpt", label: "Claude/GPT 5h", usedPercent: 0, status: "allowed", windowMinutes: 300 },
		],
	});
	expect(rows()).toEqual([
		["short", ["Gemini 5h half", "Claude/GPT 5h half"]],
		["long", ["Gemini week full", "Claude/GPT week full"]],
	]);
	expect(said(meters).map(([name, share, , near]) => [name, share, near])).toEqual([
		["Gemini 5h", "100%", true],
		["Claude/GPT 5h", "0%", false],
		["Gemini week", "57%", false],
		["Claude/GPT week", "0%", false],
	]);
	expect(meters[0]!.getAttribute("aria-label")).toMatch(/^Gemini 5h: /);
});

test("three short windows wrap in pairs and the lone third runs the row's width: never a half-width meter alone", async () => {
	const short = (name: string): PlanWindow => ({ kind: `five_hour_${name.toLowerCase()}`, label: `${name} 5h`, usedPercent: 1, status: "allowed", windowMinutes: 300 });
	await gauge({ at: 1, windows: [five(), short("Claude"), short("GPT"), week()] });
	expect(rows()).toEqual([
		["short", ["5h half", "Claude 5h half", "GPT 5h full"]],
		["long", ["Week full"]],
	]);
});

test("a meter turns amber at 80% used, warned or refused, and a refused one is full", async () => {
	const week = Date.now() + 6 * 24 * hour;
	const meters = await gauge({
		at: 1,
		plan: "Max",
		windows: [
			{ kind: "seven_day", usedPercent: 61, status: "allowed", windowMinutes: 10_080, resetsAt: week },
			{ kind: "seven_day_fable", label: "Weekly · Fable", status: "limited", windowMinutes: 10_080, resetsAt: week },
			{ kind: "overage", usedPercent: 92, status: "warning", resetsAt: week },
		],
	});
	expect(said(meters)).toEqual([
		["Week", "61%", "61%", false],
		["Week · Fable", "100%", "100%", true],
		["Extra", "92%", "92%", true],
	]);
});

test("a fresh reading keeps the rows where they were: a 5-hour window rising past half adds no meter", async () => {
	await gauge(plan(9, 39));
	const before = rows();
	await gauge(plan(62, 40));
	expect(rows()).toEqual(before);
});

test("a window whose reset has passed since it was read keeps its meter with no figure and is not amber", async () => {
	const reading = plan(9, 100);
	reading.windows[1] = { ...reading.windows[1]!, status: "limited", resetsAt: Date.now() - hour };
	const meters = await gauge(reading);
	expect(said(meters)).toEqual([
		["5h", "9%", "9%", false],
		["Week", "–", "0%", false],
	]);
	expect(meters[1]!.getAttribute("aria-label")).toBe("Week: reset");
	// Its reset is behind it: its row waits for the next reading to say the next.
	expect(resets()[1]).toBeNull();
});

test("the meters draw again when a window's reset passes", async () => {
	vi.useFakeTimers();
	const reading = plan(9, 60);
	reading.windows[1] = { ...reading.windows[1]!, resetsAt: Date.now() + 50 };
	const meters = await gauge(reading);
	expect(said(meters)[1]![1]).toBe("60%");
	await act(async () => {
		vi.advanceTimersByTime(1_200);
	});
	expect(said([...container.querySelectorAll<HTMLElement>(".plan-meter")])[1]![1]).toBe("–");
});

test("a meter's name is whole on one line, two meters to a row, and a full one runs the row", () => {
	const css = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
	const rule = (selector: string) => css.match(new RegExp(`\\n\\t${selector.replace(/\./g, "\\.")} \\{([^}]*)\\}`))?.[1] ?? "";
	expect(rule(".plan-meters")).toMatch(/grid-template-columns:\s*repeat\(2, minmax\(0, 1fr\)\)/);
	expect(rule(".plan-meter-name")).toMatch(/white-space:\s*nowrap/);
	expect(rule('.plan-meter\\[data-span="full"\\]')).toMatch(/grid-column:\s*1 \/ -1/);
});
