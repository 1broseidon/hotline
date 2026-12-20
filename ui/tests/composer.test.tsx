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

describe("keys change in place (design.md, Motion)", () => {
	async function composer(props: { state: "ready" | "thinking"; onCancel?: () => void; onSend?: () => void; onCall?: () => void }) {
		const { Composer } = await import("../src/components/Composer");
		await act(async () => root.render(<Composer personaId="ada" name="Ada" replyQuote={null} onSend={() => {}} onCall={() => {}} onCancel={() => {}} onClearReply={() => {}} {...props} />));
	}
	const places = () => [...container.querySelectorAll<HTMLElement>(".composer-place")];
	const keyIn = (place: HTMLElement) => place.querySelector<HTMLButtonElement>("button.composer-key");
	const inner = () => keyIn(places()[0]!);
	const outer = () => keyIn(places()[1]!);
	const open = () => places().map((place) => place.hasAttribute("data-open"));
	const type = async (words: string) => {
		const field = container.querySelector("textarea")!;
		const set = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value")!.set!;
		await act(async () => {
			set.call(field, words);
			field.dispatchEvent(new window.Event("input", { bubbles: true }) as never);
		});
	};

	test("two places right of the field: Dictate and Call at rest, the inner place closed and the outer Send while typing", async () => {
		await composer({ state: "ready" });
		expect(places()).toHaveLength(2);
		expect(open()).toEqual([true, true]);
		expect(inner()!.getAttribute("aria-label")).toBe("Dictate");
		const call = outer()!;
		expect(call.getAttribute("aria-label")).toBe("Call Ada");
		await type("Tidy the Phones page too");
		expect(open()).toEqual([false, true]);
		expect(inner()).toBeNull();
		// Call turns into Send where it stands: the same element, so the fill and the glyph cross.
		expect(outer()).toBe(call);
		expect(call.getAttribute("aria-label")).toBe("Send");
		expect(call.dataset["key"]).toBe("send");
		await type("");
	});

	test("a send changes both places on the one render: Send turns into Call, and Stop opens before the session says it works", async () => {
		let sent = 0;
		await composer({ state: "ready", onSend: () => sent++ });
		await type("Tidy the Phones page too");
		const send = outer()!;
		await act(async () => send.click());
		expect(sent).toBe(1);
		expect(open()).toEqual([true, true]);
		expect(outer()).toBe(send);
		expect(send.getAttribute("aria-label")).toBe("Call Ada");
		expect(inner()!.getAttribute("aria-label")).toBe("Interrupt");
		expect(inner()!.dataset["key"]).toBe("stop");
		// Stop shows no progress of its own: the teammate's mark shows the work.
		expect(inner()!.querySelector("circle")).toBeNull();
	});

	test("typing during a run shows Send in the outer place with Stop still in the inner one", async () => {
		await composer({ state: "thinking" });
		const stop = inner()!;
		const call = outer()!;
		await type("and the Desks page");
		expect(inner()).toBe(stop);
		expect(stop.getAttribute("aria-label")).toBe("Interrupt");
		expect(outer()).toBe(call);
		expect(call.getAttribute("aria-label")).toBe("Send");
		await type("");
	});

	test("Stop pressed stops the run, and a run that ends turns Stop into Dictate where it stands", async () => {
		let stopped = 0;
		await composer({ state: "thinking", onCancel: () => stopped++ });
		const stop = inner()!;
		await act(async () => stop.click());
		expect(stopped).toBe(1);
		await composer({ state: "ready", onCancel: () => stopped++ });
		expect(inner()).toBe(stop);
		expect(stop.getAttribute("aria-label")).toBe("Dictate");
		expect(container.querySelector('[aria-label="Interrupt"]')).toBeNull();
	});
});
