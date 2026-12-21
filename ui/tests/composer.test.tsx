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

describe("the keys merge and split (design.md, Motion)", () => {
	async function composer(props: { state: "ready" | "thinking"; onCancel?: () => void; onSend?: () => void; onCall?: (() => void) | undefined }) {
		const { Composer } = await import("../src/components/Composer");
		await act(async () => root.render(<Composer personaId="ada" name="Ada" replyQuote={null} onSend={() => {}} onCall={() => {}} onCancel={() => {}} onClearReply={() => {}} {...props} />));
	}
	const cluster = () => container.querySelector<HTMLElement>(".composer-keys")!;
	const count = () => cluster().dataset["keys"];
	const side = () => cluster().querySelector<HTMLButtonElement>("button.key-side");
	const edge = () => cluster().querySelector<HTMLButtonElement>("button.key-edge");
	const label = (key: HTMLElement | null) => key?.getAttribute("aria-label");
	const type = async (words: string) => {
		const field = container.querySelector("textarea")!;
		const set = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value")!.set!;
		await act(async () => {
			set.call(field, words);
			field.dispatchEvent(new window.Event("input", { bubbles: true }) as never);
		});
	};

	test("an empty field has Dictate beside Call at the edge, and typing merges them into Send, the edge key crossing where it stands", async () => {
		await composer({ state: "ready" });
		expect(count()).toBe("2");
		expect(label(side())).toBe("Dictate");
		const call = edge()!;
		expect(label(call)).toBe("Call Ada");
		await type("Tidy the Phones page too");
		expect(count()).toBe("1");
		expect(side()).toBeNull();
		expect(edge()).toBe(call);
		expect(label(call)).toBe("Send");
		expect(call.dataset["key"]).toBe("send");
		// The folded disc takes the edge's fill, so it buds back out of the same material.
		expect(cluster().querySelector<HTMLElement>(".disc-side")!.dataset["key"]).toBe("send");
		await type("");
	});

	test("the discs are drawn through the goo filter the keys carry, and the glyphs stand over them unfiltered", async () => {
		await composer({ state: "ready" });
		const discs = cluster().querySelector<HTMLElement>(".key-discs")!;
		const id = /url\(#(.+)\)/.exec(discs.style.filter)?.[1];
		expect(id).toBeDefined();
		expect(cluster().querySelector(`filter[id="${id}"] feGaussianBlur`)).not.toBeNull();
		expect(discs.getAttribute("aria-hidden")).toBe("true");
		expect(edge()!.closest(".key-discs")).toBeNull();
	});

	test("a send turns the one key into Stop on the same render, alone, before the session says it works", async () => {
		let sent = 0;
		await composer({ state: "ready", onSend: () => sent++ });
		await type("Tidy the Phones page too");
		const send = edge()!;
		await act(async () => send.click());
		expect(sent).toBe(1);
		expect(edge()).toBe(send);
		expect(label(send)).toBe("Interrupt");
		expect(count()).toBe("1");
		expect(side()).toBeNull();
		// Stop shows no progress of its own: the teammate's mark shows the work.
		expect(send.querySelector("circle")).toBeNull();
	});

	test("typing during a run buds Send out at the edge with Stop beside it", async () => {
		await composer({ state: "thinking" });
		const stop = edge()!;
		expect(label(stop)).toBe("Interrupt");
		expect(count()).toBe("1");
		await type("and the Desks page");
		expect(count()).toBe("2");
		expect(edge()).toBe(stop);
		expect(label(stop)).toBe("Send");
		expect(label(side())).toBe("Interrupt");
		await type("");
	});

	test("Stop pressed stops the run, and the run ending splits Stop back into Dictate and Call", async () => {
		let stopped = 0;
		await composer({ state: "thinking", onCancel: () => stopped++ });
		const stop = edge()!;
		await act(async () => stop.click());
		expect(stopped).toBe(1);
		await composer({ state: "ready", onCancel: () => stopped++ });
		expect(count()).toBe("2");
		expect(edge()).toBe(stop);
		expect(label(stop)).toBe("Call Ada");
		expect(label(side())).toBe("Dictate");
		expect(container.querySelector('[aria-label="Interrupt"]')).toBeNull();
	});

	test("where there is no call key, one key stands at the edge: Dictate at rest, Stop in a run", async () => {
		await composer({ state: "ready", onCall: undefined });
		expect(count()).toBe("1");
		const one = edge()!;
		expect(label(one)).toBe("Dictate");
		await composer({ state: "thinking", onCall: undefined });
		expect(edge()).toBe(one);
		expect(label(one)).toBe("Interrupt");
		expect(side()).toBeNull();
	});
});
