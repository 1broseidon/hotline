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
		root.render(<PlanGauge plan={reading} onOpen={onOpen} />);
	});
	return [...container.querySelectorAll<HTMLButtonElement>(".plan-foot button.plan-meter")];
}

/** What each meter says: its name, its share, how full its bar is, and whether it is amber. */
const said = (meters: HTMLElement[]) =>
	meters.map((meter) => [
		meter.querySelector(".plan-meter-name")?.textContent,
		meter.querySelector(".plan-meter-share")?.textContent,
		meter.querySelector<HTMLElement>(".plan-bar-fill")?.style.width,
		meter.dataset["near"] === "true",
	]);
const told = () => container.querySelector(".plan-told")?.textContent ?? null;

test("the meters are there only while the login has a plan reading", async () => {
	expect(await gauge(undefined)).toEqual([]);
	expect(container.querySelector(".plan-foot")).toBeNull();
	expect((await gauge(plan(9, 39))).length).toBe(1);
});

test("at rest it is the week alone, named whole, with its share and its bar: the 5-hour window under half has no meter", async () => {
	let read = 0;
	const meters = await gauge(plan(9, 39), () => read++);
	expect(said(meters)).toEqual([["This week", "39%", "39%", false]]);
	expect(meters[0]!.getAttribute("aria-label")).toBe("This week: 39%");
	// Nothing to open: no card, no head naming the agent, no runway.
	expect(container.querySelector(".model-head, .plan-runway, .plan-tick")).toBeNull();
	expect(document.querySelector(".plan-card")).toBeNull();
	// Drawn, it asks for a fresh reading once.
	expect(read).toBe(1);
});

test("a model's own window the plan names has a meter whenever it is read, and the 5-hour window once it is past half", async () => {
	const week = Date.now() + 6 * 24 * hour;
	const meters = await gauge({
		at: 1,
		plan: "Max",
		windows: [
			{ kind: "five_hour", usedPercent: 62, status: "allowed", windowMinutes: 300, resetsAt: Date.now() + 2 * hour },
			{ kind: "seven_day", usedPercent: 22, status: "allowed", windowMinutes: 10_080, resetsAt: week },
			{ kind: "seven_day_fable", label: "Weekly · Fable", usedPercent: 38, status: "allowed", windowMinutes: 10_080, resetsAt: week },
			// One the plan does not name, far from its limit, has no meter.
			{ kind: "seven_day_sonnet", usedPercent: 4, status: "allowed", windowMinutes: 10_080, resetsAt: week },
		],
	});
	expect(said(meters)).toEqual([
		["This week", "22%", "22%", false],
		["5 hours", "62%", "62%", false],
		["Fable", "38%", "38%", false],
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
		["This week", "61%", "61%", false],
		["Fable", "100%", "100%", true],
		["Extra", "92%", "92%", true],
	]);
});

test("a press on a meter says when it resets under them, another meter's press says its own, and a second press puts it away", async () => {
	let read = 0;
	const week = Date.now() + 8 * 24 * hour;
	const meters = await gauge(
		{
			at: 1,
			plan: "Max",
			windows: [
				{ kind: "seven_day", usedPercent: 22, status: "allowed", windowMinutes: 10_080, resetsAt: week },
				{ kind: "seven_day_fable", label: "Weekly · Fable", usedPercent: 38, status: "allowed", windowMinutes: 10_080, resetsAt: week + 24 * hour },
			],
		},
		() => read++,
	);
	expect(told()).toBeNull();
	await act(async () => meters[0]!.click());
	expect(told()).toMatch(/^This week resets \w+ \d+$/);
	expect(meters[0]!.getAttribute("aria-pressed")).toBe("true");
	expect(meters[0]!.getAttribute("aria-describedby")).toBe(container.querySelector(".plan-told")!.id);
	await act(async () => meters[1]!.click());
	expect(told()).toMatch(/^Fable resets \w+ \d+$/);
	expect(meters[0]!.getAttribute("aria-pressed")).toBe("false");
	await act(async () => meters[1]!.click());
	expect(told()).toBeNull();
	// Each press asks for a fresh reading, after the one at first draw.
	expect(read).toBe(4);
});

test("a window whose reset has passed since it was read keeps its meter with no figure and is not amber", async () => {
	const reading = plan(9, 100);
	reading.windows[1] = { ...reading.windows[1]!, status: "limited", resetsAt: Date.now() - hour };
	const meters = await gauge(reading);
	expect(said(meters)).toEqual([["This week", "–", "0%", false]]);
	expect(meters[0]!.getAttribute("aria-label")).toBe("This week: reset");
});

test("the meters draw again when a window's reset passes", async () => {
	const reading = plan(9, 60);
	reading.windows[1] = { ...reading.windows[1]!, resetsAt: Date.now() + 50 };
	const meters = await gauge(reading);
	expect(said(meters)[0]![1]).toBe("60%");
	await act(async () => new Promise((resolve) => setTimeout(resolve, 1_200)));
	expect(said([...container.querySelectorAll<HTMLElement>(".plan-meter")])[0]![1]).toBe("–");
});

test("a meter's name is whole on one line, two meters to a row, and the card's styles are gone", () => {
	const css = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
	const rule = (selector: string) => css.match(new RegExp(`\\n\\t${selector.replace(/\./g, "\\.")} \\{([^}]*)\\}`))?.[1] ?? "";
	expect(rule(".plan-meters")).toMatch(/grid-template-columns:\s*repeat\(2, minmax\(0, 1fr\)\)/);
	expect(rule(".plan-meter-name")).toMatch(/white-space:\s*nowrap/);
	for (const gone of [".plan-card", ".plan-rows", ".plan-runway", ".plan-tick", ".plan-bar-key"]) expect(css).not.toContain(`${gone} {`);
});
