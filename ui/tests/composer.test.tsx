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

	test("while a turn runs the pill has Stop, and at rest it has none (the status pill above has no Stop of its own)", async () => {
		await composer({ state: "thinking" });
		expect(keys()).toContain("Interrupt");
		await composer({ state: "ready" });
		expect(keys()).not.toContain("Interrupt");
	});
});

describe("Send becomes Stop (design.md, Motion)", () => {
	async function composer(props: { state: "ready" | "thinking"; onCancel?: () => void; onSend?: () => void }) {
		const { Composer } = await import("../src/components/Composer");
		await act(async () => root.render(<Composer personaId="ada" name="Ada" replyQuote={null} onSend={() => {}} onCancel={() => {}} onClearReply={() => {}} {...props} />));
	}
	const key = () => container.querySelector<HTMLButtonElement>("button.composer-send");
	const type = async (words: string) => {
		const field = container.querySelector("textarea")!;
		const set = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value")!.set!;
		await act(async () => {
			set.call(field, words);
			field.dispatchEvent(new window.Event("input", { bubbles: true }) as never);
		});
	};

	test("while a run goes the last key is the send key as Stop, the square over the arrow and no ring of its own; when the run ends with nothing typed it goes", async () => {
		await composer({ state: "thinking" });
		const keys = container.querySelectorAll("button.composer-key");
		expect(keys[keys.length - 1]).toBe(key()!);
		expect(key()!.getAttribute("aria-label")).toBe("Interrupt");
		expect(key()!.hasAttribute("data-run")).toBe(true);
		expect([...key()!.querySelectorAll(".send-glyph")].map((one) => one.getAttribute("class"))).toEqual(["send-glyph send-arrow", "send-glyph send-square"]);
		expect(key()!.querySelector("circle")).toBeNull();
		await composer({ state: "ready" });
		expect(key()).toBeNull();
	});

	test("one key morphs both ways: the Send pressed becomes Stop, and words typed during the run make the same key Send again", async () => {
		let sent = 0;
		await composer({ state: "ready", onSend: () => sent++ });
		await type("Tidy the Phones page too");
		const send = key()!;
		expect(send.hasAttribute("data-run")).toBe(false);
		await act(async () => send.click());
		expect(sent).toBe(1);
		// Stop at once, before the session says the run started, and the same element, so its fill and glyphs cross.
		expect(key()).toBe(send);
		expect(send.hasAttribute("data-run")).toBe(true);
		await composer({ state: "thinking", onSend: () => sent++ });
		expect(key()).toBe(send);
		await type("and the Desks page");
		expect(key()).toBe(send);
		expect(send.hasAttribute("data-run")).toBe(false);
		expect(send.getAttribute("aria-label")).toBe("Send");
		// Drafts outlive the composer: put this one away for the next test.
		await type("");
	});

	test("Stop pressed stops the run", async () => {
		let stopped = 0;
		await composer({ state: "thinking", onCancel: () => stopped++ });
		await act(async () => key()!.click());
		expect(stopped).toBe(1);
		await composer({ state: "ready", onCancel: () => stopped++ });
		expect(key()).toBeNull();
	});
});
