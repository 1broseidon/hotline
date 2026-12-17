import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { Activity } from "../src/activity";
import { WORD_MOTION, stillAfter, wordStep } from "../src/wordMotion";
import { installDom } from "./dom";

describe("a change of the status pill's words (variant C, owner 2026-12-16)", () => {
	test("new words: the width eases, the old fade out, the new fade in and are swept once, and all is still by the sweep's end", () => {
		const step = wordStep("Reading the spec", "Checking the new desk rows before merging", { reduced: false, sweeps: true });
		expect(step).toEqual({ width: true, out: 1, in: true, sweep: true });
		expect(stillAfter(step)).toBe(WORD_MOTION.sweepDelayMs + WORD_MOTION.sweepMs);
		expect(WORD_MOTION.widthMs).toBe(280);
		expect(WORD_MOTION.inMs).toBeGreaterThanOrEqual(160);
		expect(WORD_MOTION.inMs).toBeLessThanOrEqual(200);
		expect(WORD_MOTION.sweepMs).toBeGreaterThanOrEqual(600);
		expect(WORD_MOTION.sweepMs).toBeLessThanOrEqual(700);
	});

	test("the same words, the pill's first, and reduced motion move nothing", () => {
		expect(wordStep("Reading the spec", "Reading the spec", { reduced: false, sweeps: true })).toBeUndefined();
		expect(wordStep("Reading the spec", "Checking the numbers", { reduced: true, sweeps: true })).toBeUndefined();
		expect(stillAfter(undefined)).toBe(0);
	});

	test("words after the mark alone have none to fade; the mark alone after words has none to sweep", () => {
		expect(wordStep("", "Reading the spec", { reduced: false, sweeps: true })).toEqual({ width: true, out: undefined, in: true, sweep: true });
		const bare = wordStep("Reading the spec", "", { reduced: false, sweeps: true });
		expect(bare).toEqual({ width: true, out: 1, in: false, sweep: false });
		expect(stillAfter(bare)).toBe(WORD_MOTION.widthMs);
	});

	test("amber words change the same way, without the sweep", () => {
		expect(wordStep("Reading the spec", "Needs you · Allow rm -rf build", { reduced: false, sweeps: false })).toEqual({ width: true, out: 1, in: true, sweep: false });
	});

	test("a change mid-change fades the old words from where they stood, never from full again", () => {
		expect(wordStep("Reading", "Checking", { reduced: false, sweeps: true, shown: 0.4 })?.out).toBe(0.4);
		expect(wordStep("Reading", "Checking", { reduced: false, sweeps: true, shown: -0.1 })?.out).toBe(0);
		expect(wordStep("Reading", "Checking", { reduced: false, sweeps: true, shown: 1.2 })?.out).toBe(1);
	});
});

describe("the status pill drawing a change of words", () => {
	let act: typeof import("react").act;
	let root: Root;
	let container: HTMLDivElement;
	let teardown: () => Promise<void>;
	let reduced = false;
	let measure: PropertyDescriptor | undefined;

	beforeEach(async () => {
		reduced = false;
		const installed = installDom();
		teardown = installed.teardown;
		const dom = installed.dom;
		Object.assign(dom, { matchMedia: (query: string) => ({ matches: query.includes("reduce") && reduced, addEventListener() {}, removeEventListener() {} }) });
		// No layout here: a pill is as wide as its words, 7px a letter beside a 54px mark and padding.
		// happy-dom's classes are shared by every window, so it is put back after.
		measure = Object.getOwnPropertyDescriptor(dom.HTMLElement.prototype, "getBoundingClientRect");
		Object.defineProperty(dom.HTMLElement.prototype, "getBoundingClientRect", {
			configurable: true,
			value(this: HTMLElement) {
				const width = this.classList.contains("status-pill") ? 54 + (this.textContent ?? "").length * 7 : 0;
				return { x: 0, y: 0, top: 0, left: 0, right: width, bottom: 34, width, height: 34, toJSON() {} };
			},
		});
		act = (await import("react")).act;
		const { createRoot } = await import("react-dom/client");
		container = document.createElement("div");
		document.body.append(container);
		root = createRoot(container);
	});

	afterEach(async () => {
		await act(async () => root.unmount());
		const proto = (window as unknown as { HTMLElement: typeof HTMLElement }).HTMLElement.prototype;
		if (measure) Object.defineProperty(proto, "getBoundingClientRect", measure);
		else Reflect.deleteProperty(proto, "getBoundingClientRect");
		await teardown();
	});

	// Every animation in the pill (happy-dom's getAnimations reads no subtree).
	const all = (pill: HTMLElement) => [pill, ...pill.querySelectorAll<HTMLElement>("*")].flatMap((one) => one.getAnimations());

	async function say(activity: Activity) {
		const { StatusPill } = await import("../src/components/StatusPill");
		await act(async () => root.render(<StatusPill activity={activity} sleeping={false} open={false} onToggle={() => {}} />));
		const pill = container.querySelector<HTMLElement>(".status-pill")!;
		return {
			pill,
			word: pill.querySelector<HTMLElement>(".status-pill-word"),
			gone: [...pill.querySelectorAll<HTMLElement>(".status-pill-was")].map((one) => one.dataset["words"]),
		};
	}

	test("the first words simply show: nothing eases, fades or sweeps", async () => {
		const { pill, word, gone } = await say({ phase: "read", word: "Reading the spec" });
		expect(gone).toEqual([]);
		expect(pill.hasAttribute("data-moving")).toBe(false);
		expect(word?.hasAttribute("data-sweep")).toBe(false);
		expect(all(pill)).toEqual([]);
	});

	test("new words: the width eases, the old words fade over the new, one sweep crosses them, and the pill's text is only the new", async () => {
		await say({ phase: "read", word: "Reading the spec" });
		const { pill, word, gone } = await say({ phase: "read", word: "Checking the new desk rows before merging" });
		expect(pill.hasAttribute("data-moving")).toBe(true);
		expect(pill.getAnimations()).toHaveLength(1);
		expect(gone).toEqual(["Reading the spec"]);
		expect(word?.textContent).toBe("Checking the new desk rows before merging");
		expect(pill.querySelector(".status-pill-key")?.textContent).toBe("Checking the new desk rows before merging");
		expect(word?.hasAttribute("data-sweep")).toBe(true);
		// Its fade in and its one sweep.
		expect(word?.getAnimations()).toHaveLength(2);
	});

	test("then it is still: the sweep ends and the old words go", async () => {
		await say({ phase: "read", word: "Reading the spec" });
		const { pill, word } = await say({ phase: "read", word: "Checking the numbers" });
		await act(async () => {
			for (const animation of all(pill)) animation.finish();
			await Promise.resolve();
		});
		expect(pill.hasAttribute("data-moving")).toBe(false);
		expect(word?.hasAttribute("data-sweep")).toBe(false);
		expect(pill.querySelector(".status-pill-was")).toBeNull();
		expect(all(pill).filter((one) => one.playState === "running")).toEqual([]);
	});

	test("words that change again mid-change take over: one old line fading, one sweep, one width", async () => {
		await say({ phase: "read", word: "Reading the spec" });
		await say({ phase: "read", word: "Reading commits" });
		const { pill, word, gone } = await say({ phase: "edit", word: "Building the timeline graph" });
		expect(gone).toEqual(["Reading commits"]);
		expect(pill.getAnimations().length).toBeLessThanOrEqual(1);
		// "Reading commits" had not begun to show: it fades out from there, not from full.
		const out = pill.querySelector<HTMLElement>(".status-pill-was")!.getAnimations()[0]!;
		expect(Number((out.effect as KeyframeEffect).getKeyframes()[0]?.["opacity"])).toBe(0);
		expect(word?.getAnimations()).toHaveLength(2);
		expect(word?.textContent).toBe("Building the timeline graph");
	});

	test("amber words are not swept", async () => {
		await say({ phase: "read", word: "Reading the spec" });
		const { word } = await say({ phase: "blocked", word: "Needs you · Allow rm -rf build" });
		expect(word?.hasAttribute("data-sweep")).toBe(false);
		expect(word?.getAnimations()).toHaveLength(1);
	});

	test("with reduced motion the words just change", async () => {
		reduced = true;
		await say({ phase: "read", word: "Reading the spec" });
		const { pill, word, gone } = await say({ phase: "read", word: "Checking the numbers" });
		expect(gone).toEqual([]);
		expect(word?.textContent).toBe("Checking the numbers");
		expect(pill.hasAttribute("data-moving")).toBe(false);
		expect(word?.hasAttribute("data-sweep")).toBe(false);
		expect(all(pill)).toEqual([]);
	});
});
