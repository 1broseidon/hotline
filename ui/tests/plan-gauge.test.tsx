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
		name: row.querySelector(".plan-pool-name, .plan-pool-slot-name")?.textContent ?? null,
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
	// One key, the Weekly usage row: no card, no bars.
	expect(container.querySelectorAll(".plan-foot button").length).toBe(1);
	expect(container.querySelector(".plan-card, .plan-meter, .plan-bar-track")).toBeNull();
});

/** The Weekly usage row: its words, its share, its second line, and whether it is open. */
const peek = () => container.querySelector<HTMLButtonElement>(".plan-foot button.plan-peek")!;
const folded = () => ({
	title: peek().querySelector(".menu-row-title")?.textContent,
	share: peek().querySelector(".plan-peek-share")?.textContent,
	shareState: peek().querySelector<HTMLElement>(".plan-peek-share")?.dataset["state"],
	trouble: peek().querySelector(".plan-peek-trouble")?.textContent ?? null,
	troubleState: peek().querySelector<HTMLElement>(".plan-peek-trouble")?.dataset["state"],
	open: peek().getAttribute("aria-expanded"),
});
const dialsInert = () => container.querySelector(".plan-peek-inner")!.hasAttribute("inert");

test("folded by default, the plan is one row: the main week's ring, Weekly usage, its share, a chevron; the dials are closed to the keyboard and screen readers", async () => {
	await gauge({ at: 1, plan: "Max", windows: [five(), week(), fable] });
	expect(folded()).toEqual({ title: "Weekly usage", share: "38%", shareState: undefined, trouble: null, troubleState: undefined, open: "false" });
	expect(dialsInert()).toBe(true);
	expect(container.querySelector(".plan-foot")!.hasAttribute("data-open")).toBe(false);
	// The ring is the week's alone: one ring, the outer.
	expect([...peek().querySelectorAll(".plan-peek-ring g")].map((ring) => (ring as SVGGElement).dataset["ring"])).toEqual(["Week"]);
	expect(peek().getAttribute("aria-label")).toBe("Weekly usage 38%");
	expect(peek().getAttribute("aria-controls")).toBe(container.querySelector(".plan-peek-inner")!.id);
	// The dials come before the row, so they grow above it and the row stays put.
	expect(container.querySelector(".plan-foot")!.lastElementChild).toBe(peek());
});

test("a press opens the dials above the row and another folds them; Escape folds them before the menu hears it", async () => {
	await gauge({ at: 1, plan: "Max", windows: [five(), week()] });
	await act(async () => peek().click());
	expect(folded().open).toBe("true");
	expect(dialsInert()).toBe(false);
	expect(container.querySelector(".plan-foot")!.getAttribute("data-open")).toBe("true");
	// The row says the same open as folded: only its chevron turns.
	expect(folded().share).toBe("38%");
	await act(async () => peek().click());
	expect(folded().open).toBe("false");
	await act(async () => peek().click());
	let heard = false;
	const menu = (event: KeyboardEvent) => {
		if (event.key === "Escape") heard = true;
	};
	document.addEventListener("keydown", menu);
	await act(async () => {
		peek().dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
	});
	document.removeEventListener("keydown", menu);
	expect(folded().open).toBe("false");
	expect(heard).toBe(false);
	// Folded, Escape is the menu's.
	document.addEventListener("keydown", menu);
	await act(async () => {
		peek().dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
	});
	document.removeEventListener("keydown", menu);
	expect(heard).toBe(true);
});

test("open, the row is the dials' handle: its share fades in place and its words and ring go quiet, but an amber share and ring keep theirs", () => {
	const css = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
	const rule = (selector: string) => [...css.matchAll(new RegExp(`\n\t${selector.replace(/[.[\]()]/g, "\\$&")} {([^}]*)}`, "g"))].map((found) => found[1]).join("\n");
	// Only a calm share fades, by opacity, so its space is held and nothing in the row moves.
	expect(rule(".plan-foot[data-open] .plan-peek-share:not([data-state])")).toMatch(/opacity:\s*0;/);
	expect(rule(".plan-peek .plan-peek-share")).toMatch(/transition:\s*opacity 150ms/);
	expect(css).not.toMatch(/\.plan-foot\[data-open\] \.plan-peek-share[^:]*\{[^}]*display:\s*none/);
	expect(rule(".plan-foot[data-open] .plan-peek .menu-row-title")).toMatch(/color:\s*var\(--ink-2\)/);
	expect(rule(".plan-peek .menu-row-title")).toMatch(/transition:\s*color 150ms/);
	// The ring quiets only when it is not amber.
	expect(rule(".plan-foot[data-open] .plan-peek-ring g:not([data-state]) > .plan-dial-arc")).toMatch(/stroke:\s*var\(--ink-3\)/);
});

test("open, trouble on the row stays: the week's amber share and the second line are still drawn", async () => {
	await gauge({ at: 1, plan: "Max", windows: [five({ usedPercent: 100, status: "limited" }), week({ usedPercent: 86, status: "warning" })] });
	await act(async () => peek().click());
	expect(folded()).toMatchObject({ open: "true", share: "86%", shareState: "near", troubleState: "reached" });
	expect(folded().trouble).toMatch(/^5h full/);
});

test("trouble is never folded away: another pool's week near its limit says itself under the row, with its mark, in amber", async () => {
	await gauge({
		at: 1,
		windows: [five({ label: "Gemini 5h", usedPercent: 5 }), week({ label: "Gemini week", usedPercent: 16 }), { kind: "seven_day_claude_gpt", label: "Claude/GPT week", usedPercent: 86, status: "warning", windowMinutes: 10_080 }],
	});
	expect(folded()).toMatchObject({ share: "16%", shareState: undefined, trouble: "Claude/GPT week 86%", troubleState: "near" });
	expect(peek().querySelector('.plan-peek-trouble [data-mark="near"]')).not.toBeNull();
	expect(peek().getAttribute("aria-label")).toBe("Weekly usage 16%, Claude/GPT week 86%, near its limit");
});

test("a 5-hour window used up says when it is back under the row, ahead of anything only near", async () => {
	const stuck = five({ usedPercent: 100, status: "limited", resetsAt: Date.now() + 100 * 60_000 });
	await gauge({ at: 1, plan: "Max", windows: [stuck, week({ usedPercent: 52 }), { ...fable, usedPercent: 90, status: "warning" }] });
	const back = resetText(stuck.resetsAt!).replace(/^resets /, "");
	expect(folded()).toMatchObject({ share: "52%", trouble: `5h full · back ${back}`, troubleState: "reached" });
	expect(peek().querySelector('.plan-peek-trouble [data-mark="reached"]')).not.toBeNull();
	expect(peek().getAttribute("aria-label")).toBe(`Weekly usage 52%, 5h full, back ${back}`);
});

test("the week itself near its limit turns the row's share amber with its mark, and used up says full and when it is back", async () => {
	await gauge({ at: 1, plan: "Max", windows: [five({ usedPercent: 31 }), week({ usedPercent: 86, status: "warning" })] });
	expect(folded()).toMatchObject({ share: "86%", shareState: "near", trouble: null });
	expect(peek().querySelector('.plan-peek-share [data-mark="near"]')).not.toBeNull();
	const own = week({ usedPercent: 100, status: "limited" });
	await gauge({ at: 1, plan: "Max", windows: [five({ usedPercent: 31 }), own] });
	expect(folded()).toMatchObject({ share: "full", shareState: "reached", trouble: `Back ${resetText(own.resetsAt!).replace(/^resets /, "")}` });
});

test("the row is named for the main window: Weekly usage, Monthly usage, or 5h usage for a login with only 5 hours", async () => {
	await gauge({ at: 1, windows: [week({ usedPercent: 44 })] });
	expect(folded()).toMatchObject({ title: "Weekly usage", share: "44%" });
	await gauge({ at: 1, windows: [{ kind: "monthly", usedPercent: 12, status: "allowed", windowMinutes: 43_200 }, five({ usedPercent: 3 })] });
	expect(folded()).toMatchObject({ title: "Monthly usage", share: "12%" });
	await gauge({ at: 1, windows: [five({ usedPercent: 9 })] });
	expect(folded()).toMatchObject({ title: "5h usage", share: "9%" });
});

test("Claude Code: its own pool's dial, week outside and 5h inside, then Fable's week as a named dial of one ring", async () => {
	const own = week();
	await gauge({ at: 1, plan: "Max", windows: [five(), own, fable, { kind: "seven_day_sonnet", usedPercent: 4, status: "allowed", windowMinutes: 10_080 }] });
	// A window the plan does not name, far from its limit, has no dial.
	expect(said()).toEqual([
		{ name: null, figures: ["5h12%", "Week38%"], told: resets(own.resetsAt!), rings: ["Week 38", "5h 12"] },
		{ name: "Fable", figures: ["Week21%"], told: resets(fable.resetsAt!), rings: ["Week 21"] },
	]);
	// Fable has no 5 hours: its name stands in that column, so its week starts where the plan's own does, and its row has two lines like the first.
	const [, fableRow] = [...container.querySelectorAll<HTMLElement>(".plan-pool")];
	expect(fableRow!.querySelector(".plan-pool-name")).toBeNull();
	expect([...fableRow!.querySelector(".plan-pool-figures")!.children].map((one) => one.className)).toEqual(["plan-pool-slot-name", "plan-pool-figure"]);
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
	expect(row!.getAttribute("aria-label")).toBe(`5h limit reached, Week 52%, 5h back ${back.toLowerCase()}`);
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

test("a window with nothing used and no reset says there is no usage yet, so every row's last line says something", async () => {
	const gemini = week({ label: "Gemini week", usedPercent: 16 });
	await gauge({
		at: 1,
		windows: [five({ label: "Gemini 5h", usedPercent: 5 }), gemini, { kind: "seven_day_claude_gpt", label: "Claude/GPT week", usedPercent: 0, status: "allowed", windowMinutes: 10_080 }, { kind: "five_hour_claude_gpt", label: "Claude/GPT 5h", usedPercent: 0, status: "allowed", windowMinutes: 300 }],
	});
	expect(said().map((row) => row.told)).toEqual([resets(gemini.resetsAt!), "No usage yet"]);
	// Used but with no reset said: nothing claimed, the line held as a space.
	await gauge({ at: 1, windows: [{ kind: "seven_day", usedPercent: 30, status: "allowed", windowMinutes: 10_080 }] });
	expect(said()[0]!.told).toBe("\u00a0");
});

test("the 5 hours and the week stand on fixed columns, and the near or reached mark follows its figure so no name leaves its column", async () => {
	await gauge({ at: 1, windows: [five({ usedPercent: 100, status: "limited" }), week({ usedPercent: 86, status: "warning" })] });
	const figures = container.querySelector(".plan-pool-figures")!;
	expect(figures.getAttribute("data-slots")).toBe("two");
	expect([...figures.querySelectorAll(".plan-pool-figure")].map((one) => [...one.children].map((part) => part.getAttribute("class") ?? part.getAttribute("data-mark")))).toEqual([
		["plan-pool-period", "plan-pool-share", "plan-pool-mark"],
		["plan-pool-period", "plan-pool-share", "plan-pool-mark"],
	]);
	// A plan with no 5 hours anywhere keeps one column: no empty first one.
	await gauge({ at: 1, windows: [week()] });
	expect(container.querySelector(".plan-pool-figures")!.getAttribute("data-slots")).toBe("one");
	expect(container.querySelector("[data-empty]")).toBeNull();
});

test("the rings: the week outside at 11.875 (2.25 wide), a clear 2.5, the 5 hours inside at 7.375 (1.75 wide), flat ends drawn as far round as used", async () => {
	await gauge({ at: 1, windows: [five({ usedPercent: 5 }), week({ usedPercent: 16 }), fable] });
	const [both, one] = [...container.querySelectorAll<SVGSVGElement>(".plan-dial")];
	expect(both!.getAttribute("viewBox")).toBe("0 0 26 26");
	const ring = (svg: SVGSVGElement, at: string) => svg.querySelector<SVGCircleElement>(`[data-at="${at}"] .plan-dial-arc`)!;
	const [outer, inner] = [ring(both!, "outer"), ring(both!, "inner")];
	expect([outer.getAttribute("r"), outer.getAttribute("stroke-width")]).toEqual(["11.875", "2.25"]);
	expect([inner.getAttribute("r"), inner.getAttribute("stroke-width")]).toEqual(["7.375", "1.75"]);
	// The gap between them: the outer's inner edge less the inner's outer edge.
	expect(11.875 - 2.25 / 2 - (7.375 + 1.75 / 2)).toBe(2.5);
	expect(outer.getAttribute("stroke-linecap")).toBe("butt");
	// 5% and 16% are drawn as 5% and 16% of their rings, nothing added.
	const drawn = (circle: SVGCircleElement) => Number(circle.getAttribute("stroke-dasharray")!.split(" ")[0]);
	expect(drawn(inner)).toBeCloseTo(2 * Math.PI * 7.375 * 0.05, 5);
	expect(drawn(outer)).toBeCloseTo(2 * Math.PI * 11.875 * 0.16, 5);
	// A pool of one ring has the outer only, at the same size and width.
	expect(one!.querySelectorAll("g").length).toBe(1);
	expect([ring(one!, "outer").getAttribute("r"), ring(one!, "outer").getAttribute("stroke-width")]).toEqual(["11.875", "2.25"]);
});

test("1% still shows as a short arc, no longer than a sliver, and none used draws nothing", async () => {
	await gauge({ at: 1, windows: [five({ usedPercent: 1 }), week({ usedPercent: 0 })] });
	const arc = (at: string) => container.querySelector<SVGCircleElement>(`[data-at="${at}"] .plan-dial-arc`)!;
	const inner = Number(arc("inner").getAttribute("stroke-dasharray")!.split(" ")[0]);
	expect(inner).toBe(1.5);
	expect(inner / (2 * Math.PI * 7.375)).toBeLessThan(0.04);
	expect(arc("outer").getAttribute("opacity")).toBe("0");
});

test("the dial is the band gauge's drawing and only an arc moves: every line keeps its height", () => {
	const css = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
	// Every block the selector heads, alone or as the last of a list.
	const rule = (selector: string) => [...css.matchAll(new RegExp(`\n\t${selector.replace(/\./g, "\\.")} {([^}]*)}`, "g"))].map((found) => found[1]).join("\n");
	expect(rule(".plan-dial-arc")).toMatch(/transition:\s*stroke-dasharray/);
	// On the pane's grid under the Agent row: the dial in the icon column (centred on 24, 24 wide), the words on the text edge (44).
	// From the fill edge (8): 3 in, a 26px dial centred on 24, 7 to the words on 44.
	expect(rule(".plan-pools")).toMatch(/padding:\s*12px 0 12px 3px/);
	expect(rule(".plan-pool")).toMatch(/grid-template-columns:\s*26px minmax\(0, 1fr\)/);
	expect(rule(".plan-pool")).toMatch(/column-gap:\s*7px/);
	expect(rule(".plan-dial")).toMatch(/width:\s*26px/);
	// One alignment only.
	expect(css).not.toContain("data-plan-dial");
	// Flat ends; the inner ring a step softer than the outer; amber whole on a ring near or at its limit.
	expect(rule(".plan-dial-arc")).toMatch(/stroke-linecap:\s*butt/);
	expect(rule(".plan-dial-arc")).toMatch(/var\(--ink\) 88%/);
	expect(rule('.plan-dial \\[data-at="inner"\\] > .plan-dial-arc')).toMatch(/var\(--ink\) 60%/);
	expect(rule(".plan-dial \\[data-state\\] > .plan-dial-arc")).toMatch(/stroke:\s*var\(--warn\)/);
	// One gap: 12 under the Agent row and 12 between pools; lines on a 4px rhythm; the week on a fixed column.
	// Folded, the Weekly usage row touches the Agent row as menu rows do; open, the dials stand 12 from each.
	expect(rule(".menu-foot > .menu-row \\+ .plan-foot")).toMatch(/margin-top:\s*0/);
	expect(rule(".plan-pools")).toMatch(/gap:\s*12px/);
	// The dials grow in about 150ms, and not at all with reduced motion.
	expect(rule(".plan-peek-body")).toMatch(/transition:\s*grid-template-rows 150ms/);
	expect(css).toMatch(/prefers-reduced-motion: reduce\) \{\s*\.plan-peek-body \{\s*transition: none;/);
	expect(rule(".plan-pool-name")).toMatch(/line-height:\s*16px/);
	expect(rule(".plan-pool-figures")).toMatch(/line-height:\s*20px/);
	expect(rule(".plan-pool-figures")).toMatch(/grid-template-columns:\s*64px auto/);
	expect(rule(".plan-pool-told")).toMatch(/line-height:\s*16px/);
	expect(rule(".plan-pool-told")).toMatch(/white-space:\s*nowrap/);
	// The smallest text is the app's 11px (--text-xs).
	expect(rule(".plan-pool-told")).toMatch(/font-size:\s*var\(--text-xs\)/);
	// Its own block, apart from its neighbours.
	expect(css).toContain("plan dials (begin)");
	expect(css).toContain("plan dials (end)");
});
