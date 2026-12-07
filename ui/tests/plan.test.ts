import { describe, expect, test } from "bun:test";
import { meterWindows, planAccount, planAsOf, resetText, rolledOver, windowName, windowUse } from "../src/plan";
import type { PlanWindow } from "../src/generated/contract";

describe("a plan's limits", () => {
	test("a meter describes the window's rounded use, warning or reached limit", () => {
		expect(windowUse({ kind: "seven_day", usedPercent: 61.4, status: "allowed" })).toBe("61%");
		expect(windowUse({ kind: "seven_day", status: "warning" })).toBe("near the limit");
		expect(windowUse({ kind: "five_hour", usedPercent: 100, status: "limited" })).toBe("limit reached");
	});

	test("the main meter prefers the weekly window, then the month or longest window", () => {
		const five: PlanWindow = { kind: "five_hour", usedPercent: 9, status: "allowed", windowMinutes: 300 };
		const week: PlanWindow = { kind: "seven_day", usedPercent: 39, status: "allowed", windowMinutes: 10_080 };
		const opus: PlanWindow = { kind: "seven_day_opus", usedPercent: 85, status: "allowed", windowMinutes: 10_080 };
		const month: PlanWindow = { kind: "monthly", usedPercent: 12, status: "allowed", windowMinutes: 43_200 };
		const main = (windows: PlanWindow[]) => meterWindows({ at: 1, windows })[0]?.kind;
		expect(main([five, opus, week])).toBe("seven_day");
		expect(main([month, five])).toBe("monthly");
		expect(main([five])).toBe("five_hour");
		expect(main([five, opus])).toBe("seven_day_opus");
		expect(main([{ kind: "overage", usedPercent: 3, status: "allowed" }])).toBeUndefined();
	});

	test("a reset reads as near as it is", () => {
		const now = new Date(2026, 9, 29, 10, 0).getTime();
		expect(resetText(new Date(2026, 9, 29, 21, 0).getTime(), now)).toMatch(/^resets 9/);
		expect(resetText(new Date(2026, 9, 31, 21, 0).getTime(), now)).toMatch(/^resets Sat/);
		expect(resetText(new Date(2026, 10, 12, 9, 0).getTime(), now)).toMatch(/^resets Nov 12/);
	});

	test("an Antigravity refusal without a named window is shown as a reached limit; a plan name alone has no meter", () => {
		const reached: PlanWindow = { kind: "limit", status: "limited", resetsAt: Date.now() + 3 * 3_600_000 };
		const plan = { at: 1, plan: "Google AI Pro", windows: [reached] };
		expect(meterWindows(plan)).toEqual([reached]);
		expect(windowName(reached)).toBe("Limit");
		expect(windowUse(reached)).toBe("limit reached");
		expect(planAccount(plan)).toBe("Google AI Pro subscription");
		// A plan only named shows no gauge, as before.
		expect(meterWindows({ at: 1, plan: "Google AI Pro", windows: [] })).toEqual([]);
	});

	test("Claude Code's model allowance and extra usage read as the plan names them, and a kind never heard of as words without its length", () => {
		expect(windowName({ kind: "seven_day_opus", status: "allowed" })).toBe("Opus");
		// What Claude Code 2.1.322 reports after a reply, and what its own
		// messages call it: "your Fable limit", "usage credits".
		expect(windowName({ kind: "seven_day_overage_included", status: "limited" })).toBe("Fable");
		expect(windowName({ kind: "overage", status: "allowed" })).toBe("Extra");
		// The read out of band names a model's own window, which wins.
		expect(windowName({ kind: "seven_day_fable", label: "Weekly · Fable", status: "allowed" })).toBe("Fable");
		expect(windowName({ kind: "seven_day_oauth_apps", status: "warning" })).toBe("Oauth apps");
		expect(windowName({ kind: "five_hour_priority", status: "warning" })).toBe("Priority");
		expect(windowName({ kind: "burst", status: "warning" })).toBe("Burst");
	});

	test("the head names the plan when the reading says it", () => {
		expect(planAccount(undefined)).toBe("");
		expect(planAccount({ at: 1, windows: [] })).toBe("");
		// A plan the agent names with no windows read: its name alone.
		expect(planAccount({ at: 1, windows: [], plan: "Google AI Pro" })).toBe("Google AI Pro");
		expect(planAccount({ at: 1, windows: [{ kind: "five_hour", status: "allowed" }] })).toBe("subscription");
		expect(planAccount({ at: 1, plan: "Max", windows: [{ kind: "five_hour", status: "allowed" }] })).toBe("Max subscription");
		expect(planAccount({ at: 1, plan: "ChatGPT Pro", windows: [{ kind: "seven_day", status: "allowed" }] })).toBe("ChatGPT Pro subscription");
	});
});

describe("a window past its reset", () => {
	const now = new Date(2026, 10, 10, 12, 0).getTime();
	const hour = 3_600_000;

	test("holds no figure and no refusal until it is read again, and keeps its line, its length and its reset", () => {
		const five: PlanWindow = { kind: "five_hour", usedPercent: 100, status: "limited", windowMinutes: 300, resetsAt: now - hour };
		const week: PlanWindow = { kind: "seven_day", usedPercent: 39, status: "allowed", windowMinutes: 10_080, resetsAt: now + 50 * hour };
		const plan = { at: now - 6 * hour, plan: "Max", windows: [five, week] };
		expect(rolledOver(five, now)).toBe(true);
		expect(rolledOver(week, now)).toBe(false);
		const current = planAsOf(plan, now);
		expect(current.windows).toEqual([{ kind: "five_hour", status: "allowed", windowMinutes: 300, resetsAt: now - hour }, week]);
		expect(current.plan).toBe("Max");
		expect(windowUse(current.windows[0]!, now)).toBe("reset");
		// Nothing past its reset: the same reading.
		const fresh = { at: now, windows: [week] };
		expect(planAsOf(fresh, now)).toBe(fresh);
	});
});
