import { afterEach, beforeEach, expect, test, vi } from "bun:test";
import { readFileSync } from "node:fs";
import type { Root } from "react-dom/client";
import type { PlanUsage, PlanWindow } from "../src/generated/contract";
import { resetText } from "../src/plan";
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
	return [...container.querySelectorAll<HTMLElement>(".plan-foot .plan-pool")];
}

/** What each pool's row says: its name (or null), its figures, its line under them, and its dial's rings (outer first) with how much each is used and its state. */
const said = () =>
	[...container.querySelectorAll<HTMLElement>(".plan-foot .plan-pool")].map((row) => ({
		name: row.querySelector(".plan-pool-name")?.textContent ?? null,
		figures: [...row.querySelectorAll<HTMLElement>(".plan-pool-figure")].map((one) => `${one.dataset["state"] === undefined ? "" : `${one.dataset["state"]} `}${one.textContent}`),
		told: row.querySelector(".plan-pool-told")?.textContent,
		rings: [...row.querySelectorAll<SVGGElement>(".plan-dial g")].map(
			(ring) => `${ring.dataset["ring"]} ${ring.querySelector<SVGElement>(".plan-dial-arc")?.dataset["used"]}${ring.dataset["state"] === undefined ? "" : ` ${ring.dataset["state"]}`}`,
		),
	}));
const week = (extra: Partial<PlanWindow> = {}): PlanWindow => ({ kind: "seven_day", usedPercent: 38, status: "allowed", windowMinutes: 10_080, resetsAt: Date.now() + 3 * 24 * hour, ...extra });
const five = (extra: Partial<PlanWindow> = {}): PlanWindow => ({ kind: "five_hour", usedPercent: 12, status: "allowed", windowMinutes: 300, resetsAt: Date.now() + 2 * hour, ...extra });
const fable: PlanWindow = { kind: "seven_day_fable", label: "Weekly · Fable", usedPercent: 21, status: "allowed", windowMinutes: 10_080, resetsAt: Date.now() + 5 * 24 * hour };
/** "Resets" and when, as the row says it. */
const resets = (at: number) => `Resets ${resetText(at).replace(/^resets /, "")}`;

test("the dials are there only while the login has a plan reading, and ask for a fresh one once drawn", async () => {
	expect(await gauge(undefined)).toEqual([]);
	expect(container.querySelector(".plan-foot")).toBeNull();
	let read = 0;
	expect((await gauge(plan(9, 39), () => read++)).length).toBe(1);
	expect(read).toBe(1);
	// Nothing to open: no key, no card, no bars.
	expect(container.querySelector(".plan-foot button, .plan-card, .plan-meter, .plan-bar-track")).toBeNull();
});

test("Claude Code: its own pool's dial, week outside and 5h inside, then Fable's week as a named dial of one ring", async () => {
	const own = week();
	await gauge({ at: 1, plan: "Max", windows: [five(), own, fable, { kind: "seven_day_sonnet", usedPercent: 4, status: "allowed", windowMinutes: 10_080 }] });
	// A window the plan does not name, far from its limit, has no dial.
	expect(said()).toEqual([
		{ name: null, figures: ["5h12%", "Week38%"], told: resets(own.resetsAt!), rings: ["Week 38", "5h 12"] },
		{ name: "Fable", figures: ["Week21%"], told: resets(fable.resetsAt!), rings: ["Week 21"] },
	]);
	const [mine] = await gauge({ at: 1, plan: "Max", windows: [five(), own, fable] });
	expect(mine!.getAttribute("role")).toBe("img");
	expect(mine!.getAttribute("aria-label")).toBe(`5h 12%, Week 38%, ${resets(own.resetsAt!).toLowerCase()}`);
});

test("Codex: one dial, two rings, and no pool name", async () => {
	const own = week({ usedPercent: 44 });
	await gauge({ at: 1, plan: "Pro", windows: [five({ usedPercent: 7 }), own] });
	expect(said()).toEqual([{ name: null, figures: ["5h7%", "Week44%"], told: resets(own.resetsAt!), rings: ["Week 44", "5h 7"] }]);
});

test("Antigravity as the desk reads agy usage: a dial per pool, each named, the main pool first", async () => {
	// The windows in the order and shape agy_usage.rs gives two groups: the main pool's kinds stay the plan's, named by the pool.
	const gemini = week({ label: "Gemini week", usedPercent: 14 });
	const other: PlanWindow = { kind: "seven_day_claude_gpt", label: "Claude/GPT week", usedPercent: 0, status: "allowed", windowMinutes: 10_080, resetsAt: Date.now() + 5 * 24 * hour + hour };
	await gauge({
		at: 1,
		windows: [five({ label: "Gemini 5h", usedPercent: 18 }), gemini, other, { kind: "five_hour_claude_gpt", label: "Claude/GPT 5h", usedPercent: 0, status: "allowed", windowMinutes: 300 }],
	});
	expect(said()).toEqual([
		{ name: "Gemini", figures: ["5h18%", "Week14%"], told: resets(gemini.resetsAt!), rings: ["Week 14", "5h 18"] },
		{ name: "Claude/GPT", figures: ["5h0%", "Week0%"], told: resets(other.resetsAt!), rings: ["Week 0", "5h 0"] },
	]);
});

test("a week alone is one dial of one ring; a month alone is the same, its outer ring the month", async () => {
	const own = week({ usedPercent: 44 });
	await gauge({ at: 1, plan: "Plus", windows: [own] });
	expect(said()).toEqual([{ name: null, figures: ["Week44%"], told: resets(own.resetsAt!), rings: ["Week 44"] }]);
	const month: PlanWindow = { kind: "monthly", usedPercent: 12, status: "allowed", windowMinutes: 43_200, resetsAt: Date.now() + 20 * 24 * hour };
	await gauge({ at: 1, windows: [month] });
	expect(said()).toEqual([{ name: null, figures: ["Month12%"], told: resets(month.resetsAt!), rings: ["Month 12"] }]);
	// With a 5-hour window the month is its outer ring.
	await gauge({ at: 1, windows: [month, five({ usedPercent: 3 })] });
	expect(said()[0]!.rings).toEqual(["Month 12", "5h 3"]);
});

test("the 5-hour window is always there at any share, and a fresh reading never moves a row", async () => {
	await gauge(plan(0, 39));
	expect(said()[0]!.figures).toEqual(["5h0%", "Week39%"]);
	const before = container.querySelector(".plan-pool")!.outerHTML.replace(/data-used="\d+"|stroke-dasharray="[^"]+"|\d+%|opacity="0"/g, "").replace(/\s+/g, " ");
	await gauge(plan(62, 40));
	expect(said()[0]!.figures).toEqual(["5h62%", "Week40%"]);
	// Only the figures and the arcs change: the same lines, the same rings, the same structure.
	expect(container.querySelector(".plan-pool")!.outerHTML.replace(/data-used="\d+"|stroke-dasharray="[^"]+"|\d+%|opacity="0"/g, "").replace(/\s+/g, " ")).toBe(before);
});

test("near its limit a window's arc is amber and it carries a triangle: not colour alone", async () => {
	const own = week({ usedPercent: 86, status: "warning" });
	await gauge({ at: 1, plan: "Max", windows: [five({ usedPercent: 31 }), own] });
	expect(said()).toEqual([{ name: null, figures: ["5h31%", "near Week86%"], told: resets(own.resetsAt!), rings: ["Week 86 near", "5h 31"] }]);
	expect(container.querySelector('.plan-pool-figure[data-state="near"] [data-mark="near"]')).not.toBeNull();
	// Past 80% used is near even when the reading says allowed.
	await gauge({ at: 1, windows: [week({ usedPercent: 81 })] });
	expect(said()[0]!.figures).toEqual(["near Week81%"]);
});

test("reached: a barred circle and full, the arc whole and amber, and the line under says when it is back", async () => {
	const stuck = five({ usedPercent: 100, status: "limited", resetsAt: Date.now() + 100 * 60_000 });
	const [row] = await gauge({ at: 1, plan: "Max", windows: [stuck, week({ usedPercent: 52 })] });
	const back = resetText(stuck.resetsAt!).replace(/^resets /, "");
	expect(said()).toEqual([{ name: null, figures: ["reached 5hfull", "Week52%"], told: `5h back ${back}`, rings: ["Week 52", "5h 100 reached"] }]);
	expect(container.querySelector('.plan-pool-figure[data-state="reached"] [data-mark="reached"]')).not.toBeNull();
	expect(row!.getAttribute("aria-label")).toBe(`5h limit reached, Week 52%, 5h back ${back}`);
});

test("a window whose reset has passed since it was read keeps its ring with no figure and is not amber", async () => {
	const reading = plan(9, 100);
	reading.windows[1] = { ...reading.windows[1]!, status: "limited", resetsAt: Date.now() - hour };
	await gauge(reading);
	expect(said()[0]!.figures).toEqual(["5h9%", "Week–"]);
	expect(said()[0]!.rings).toEqual(["Week 0", "5h 9"]);
	// Its reset is behind it: the line says the 5 hours' until the next reading.
	expect(said()[0]!.told).toMatch(/^Resets /);
});

test("the dials draw again when a window's reset passes", async () => {
	vi.useFakeTimers();
	const reading = plan(9, 60);
	reading.windows[1] = { ...reading.windows[1]!, resetsAt: Date.now() + 50 };
	await gauge(reading);
	expect(said()[0]!.figures[1]).toBe("Week60%");
	await act(async () => {
		vi.advanceTimersByTime(1_200);
	});
	expect(said()[0]!.figures[1]).toBe("Week–");
});

test("the dial is the band gauge's drawing and only an arc moves: every line keeps its height", () => {
	const css = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
	// Every block the selector heads, alone or as the last of a list.
	const rule = (selector: string) => [...css.matchAll(new RegExp(`\n\t${selector.replace(/\./g, "\\.")} {([^}]*)}`, "g"))].map((found) => found[1]).join("\n");
	expect(rule(".plan-dial-arc")).toMatch(/stroke-linecap:\s*round/);
	expect(rule(".plan-dial-arc")).toMatch(/transition:\s*stroke-dasharray/);
	expect(rule(".plan-pool")).toMatch(/min-height:\s*36px/);
	expect(rule(".plan-pool-told")).toMatch(/white-space:\s*nowrap/);
	// The smallest text is the app's 11px (--text-xs).
	expect(rule(".plan-pool-told")).toMatch(/font-size:\s*var\(--text-xs\)/);
	// Its own block, apart from its neighbours.
	expect(css).toContain("plan dials (begin)");
	expect(css).toContain("plan dials (end)");
});
