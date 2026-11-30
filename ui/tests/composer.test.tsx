import { afterEach, beforeEach, describe, expect, mock, test } from "bun:test";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

// Rendering needs the shell's platform and motion preference, not a live desk.
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });

// The mic shows where this Mac can hear.
const real = await import("../src/voice/transcription");
mock.module("../src/voice/transcription", () => ({ ...real, hearsOnThisMac: async () => true }));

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

describe("the composer's right edge without a call key", () => {
	async function composer(props: { onCall?: () => void; draft?: string; state?: "ready" | "thinking"; stopOnCard?: boolean } = {}) {
		const { Composer } = await import("../src/components/Composer");
		await act(async () =>
			root.render(<Composer personaId="ada" name="Ada" state="ready" replyQuote={null} onSend={() => {}} onCancel={() => {}} onClearReply={() => {}} {...props} />),
		);
	}
	const keys = () => [...container.querySelectorAll("button.composer-key")].map((key) => key.getAttribute("aria-label"));

	test("the mic is the last key with the field empty, and no hidden Send holds the slot", async () => {
		await composer();
		expect(keys().at(-1)).toBe("Dictate");
		expect(container.querySelector('[aria-label="Send"]')).toBeNull();
	});

	test("the call key stays the last key where calls are available", async () => {
		await composer({ onCall: () => {} });
		expect(keys().slice(-2)).toEqual(["Dictate", "Call Ada"]);
	});

	test("while a turn runs the pill has Stop, unless the work card above carries it", async () => {
		await composer({ state: "thinking" });
		expect(keys()).toContain("Interrupt");
		await composer({ state: "thinking", stopOnCard: true });
		expect(keys()).not.toContain("Interrupt");
	});
});

describe("the model chip in the composer (trial, 2026-11-30: the mockups' C)", () => {
	async function composer(props: { state?: "ready" | "thinking"; work?: boolean; line?: string; mark?: string | null; pressed?: string[]; boxWidth?: number } = {}) {
		const { Composer, ModelChip } = await import("../src/components/Composer");
		const pressed = props.pressed ?? [];
		// The composer's own width, as the window lays it out: what the chip measures.
		const width = props.boxWidth ?? 688;
		const real = window.HTMLElement.prototype.getBoundingClientRect;
		window.HTMLElement.prototype.getBoundingClientRect = function (this: HTMLElement) {
			return this.classList.contains("composer") ? ({ left: 0, right: width, top: 0, bottom: 40, width, height: 40, x: 0, y: 0, toJSON: () => ({}) } as DOMRect) : real.call(this);
		};
		await act(async () =>
			root.render(
				<Composer
					personaId="ada"
					name="Ada"
					state={props.state ?? "ready"}
					replyQuote={null}
					onSend={() => {}}
					onCall={() => {}}
					onCancel={() => {}}
					onClearReply={() => {}}
					{...(props.work === true ? { work: { activity: { phase: "search" as const, word: "Comparing three boiler services" }, sleeping: false, open: false, onToggle: () => {} } } : {})}
					modelKey={<ModelChip mark={props.mark === undefined ? "google" : props.mark} line={props.line ?? "Gemini 4 Neon · High"} onPress={() => pressed.push("model")} />}
				/>,
			),
		);
		window.HTMLElement.prototype.getBoundingClientRect = real;
	}
	const chip = () => container.querySelector<HTMLButtonElement>("button.composer-model")!;
	const row = () => [...container.querySelector(".composer")!.children].map((one) => one.className.split(" ").find((name) => name.startsWith("composer-")) ?? one.className);

	test("says what runs the teammate with its mark, quiet, at the pill's right before the voice keys, and a press opens the Model page", async () => {
		const pressed: string[] = [];
		await composer({ pressed });
		expect(chip().querySelector(".mark")).not.toBeNull();
		expect(chip().querySelector(".composer-model-words")?.textContent).toBe("Gemini 4 Neon · High");
		expect(chip().title).toBe("Model");
		expect(chip().getAttribute("aria-label")).toBe("Model, Gemini 4 Neon · High");
		expect(row()).toEqual(["composer-key", "composer-body", "composer-model", "composer-key", "composer-key"]);
		await act(async () => chip().click());
		expect(pressed).toEqual(["model"]);
	});

	test("while a turn runs it stands on the bottom row after what the teammate is doing, before Stop, hiding none of them", async () => {
		await composer({ state: "thinking", work: true });
		expect(container.querySelector(".composer")?.hasAttribute("data-work")).toBe(true);
		expect(row()).toEqual(["composer-key", "composer-work", "composer-body", "composer-model", "composer-key", "composer-key", "composer-key"]);
		expect(container.querySelector('[aria-label="Interrupt"]')).not.toBeNull();
		expect(container.querySelector(".composer-work-word")?.textContent).toBe("Comparing three boiler services");
	});

	test("in a narrow composer it is the mark alone, the words in its name, and nothing else goes", async () => {
		const { CHIP_WORDS_FROM } = await import("../src/components/Composer");
		expect(CHIP_WORDS_FROM).toBe(520);
		await composer({ boxWidth: 452 });
		expect(chip().hasAttribute("data-narrow")).toBe(true);
		expect(chip().querySelector(".composer-model-words")).toBeNull();
		expect(chip().querySelector(".mark")).not.toBeNull();
		expect(chip().getAttribute("aria-label")).toBe("Model, Gemini 4 Neon · High");
		expect(container.querySelector('[aria-label="Attach a file"]')).not.toBeNull();
		expect(container.querySelector('[aria-label="Call Ada"]')).not.toBeNull();
		// With no mark to stand for them, the words stay.
		await composer({ boxWidth: 452, mark: null });
		expect(chip().querySelector(".composer-model-words")?.textContent).toBe("Gemini 4 Neon · High");
		// The window widens: the composer's size changing brings the words back, measured again.
		const heard: Array<() => void> = [];
		const Observer = class {
			constructor(private readonly on: () => void) {}
			observe() {
				heard.push(this.on);
			}
			disconnect() {}
		};
		Object.assign(globalThis, { ResizeObserver: Observer });
		await act(async () => root.unmount());
		const { createRoot } = await import("react-dom/client");
		root = createRoot(container);
		await composer({ boxWidth: 452 });
		expect(chip().hasAttribute("data-narrow")).toBe(true);
		const real = window.HTMLElement.prototype.getBoundingClientRect;
		window.HTMLElement.prototype.getBoundingClientRect = function (this: HTMLElement) {
			return this.classList.contains("composer") ? ({ left: 0, right: 688, top: 0, bottom: 40, width: 688, height: 40, x: 0, y: 0, toJSON: () => ({}) } as DOMRect) : real.call(this);
		};
		await act(async () => {
			for (const on of heard) on();
		});
		window.HTMLElement.prototype.getBoundingClientRect = real;
		Reflect.deleteProperty(globalThis, "ResizeObserver");
		expect(chip().hasAttribute("data-narrow")).toBe(false);
		expect(chip().querySelector(".composer-model-words")?.textContent).toBe("Gemini 4 Neon · High");
	});

	test("its hover is the keys' fill and the full ink; at rest the placeholder's softer ink", async () => {
		const { readFileSync } = await import("node:fs");
		const css = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
		expect(css).toMatch(/\n\t\.composer-model \{[^}]*color: var\(--ink-3\);/);
		expect(css).toMatch(/\n\t\.composer-model:hover \{\n\t\tbackground: var\(--fill-hover\);\n\t\tcolor: var\(--ink\);/);
		expect(css).toMatch(/\n\t\.composer textarea::placeholder \{\n\t\tcolor: var\(--ink-3\);/);
	});

	test("no composer has it unless handed it: a thread's composer goes to the thread, which may run another agent or model", async () => {
		const { readFileSync } = await import("node:fs");
		for (const file of ["../src/components/ThreadPage.tsx", "../src/components/thread/ThreadComposer.tsx"]) {
			expect(readFileSync(new URL(file, import.meta.url), "utf8")).not.toContain("modelKey");
		}
	});
});
