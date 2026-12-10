import { describe, expect, test } from "bun:test";
import type { TranscriptEvent } from "../src/generated/contract";
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { untouched } = await import("../src/components/Starters");

const line = (kind: string, id: string) => ({ kind, id, ts: 1 }) as unknown as TranscriptEvent;

describe("the starter card", () => {
	test("shows on a tape where nothing has been said", () => {
		expect(untouched([], false)).toBe(true);
		expect(untouched([line("chapter", "c1")], false)).toBe(true);
	});

	test("goes once the person, a handoff or the teammate has spoken", () => {
		expect(untouched([line("user", "u1")], false)).toBe(false);
		expect(untouched([line("delivery", "handoff:1")], false)).toBe(false);
		expect(untouched([line("agent", "a1")], false)).toBe(false);
	});

	test("a window opened on a long tape's last lines is never a first conversation", () => {
		expect(untouched([line("tool", "t1"), line("turn", "t2")], true)).toBe(false);
	});
});

describe("what the starters ask", async () => {
	const { startersFor } = await import("../src/components/Starters");
	const { FIRST_GOAL } = await import("../src/goals");

	test("the first teammate, made to help with anything, is asked what anyone asks a new helper", () => {
		expect(startersFor({ goal: FIRST_GOAL }, true)).toEqual(["What can you do?", "Plan my week with me", "Help me write something"]);
	});

	test("a teammate in its own folder with a goal of its own starts on that goal", () => {
		const prompts = startersFor({ goal: "Keep the household running: bills, renewals and the calendar." }, true);
		expect(prompts).toContain("Where should we start?");
		expect(prompts.join(" ")).not.toContain("game");
	});

	test("with no goal it makes something, and in a project it reads the code", () => {
		expect(startersFor({ goal: "  " }, true)).toContain("Make a small game here");
		expect(startersFor({ goal: "Keep the household running." }, false)[0]).toBe("How is this built?");
	});

	test("every starter is a pill's few words", () => {
		for (const [goal, own] of [[FIRST_GOAL, true], ["Code things.", true], ["", true], ["", false]] as const) {
			for (const prompt of startersFor({ goal }, own)) expect(prompt.split(" ").length).toBeLessThanOrEqual(5);
		}
	});
});
