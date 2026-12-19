import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

// Loading the window's modules reads the platform and the media queries it
// watches from `window`, before any test has a DOM.
const query = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
Object.assign(globalThis, { window: { matchMedia: query } });
const { App } = await import("../src/App");
const { replaceDesks } = await import("../src/desks");

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

/** What the fake core says `welcome` is; everything else it answers empty. */
let setUp: boolean;

/** A core that takes the hello, answers every view empty, `welcome` with `setUp`, and refuses the rest. */
class FakeCore {
	static readonly OPEN = 1;
	readyState = 1;
	onopen: (() => void) | null = null;
	onmessage: ((message: { data: string }) => void) | null = null;
	onclose: (() => void) | null = null;
	onerror: (() => void) | null = null;
	constructor(readonly url: string) {
		setTimeout(() => this.onopen?.(), 0);
	}
	send(data: string) {
		const frame = JSON.parse(data) as Record<string, unknown>;
		const id = frame["id"];
		const reply = (answer: Record<string, unknown>) => setTimeout(() => this.onmessage?.({ data: JSON.stringify(answer) }), 0);
		if ("sub" in frame) {
			reply({ id, ok: true });
			reply({ sub: id, snapshot: [] });
		} else if (frame["cmd"] === "client.hello") {
			reply({ id, ok: true, result: { capabilities: ["threads", "threads2"] } });
		} else if (frame["cmd"] === "welcome") {
			reply({ id, ok: true, result: { providers: [], harnesses: [], defaultBackendId: "hotline", canRun: false, teammates: 0, setUp } });
		} else if ("cmd" in frame) {
			reply({ id, ok: false, error: "Not in this test." });
		}
	}
	close() {
		if (this.readyState === 3) return;
		this.readyState = 3;
		this.onclose?.();
	}
}

let act: typeof import("react").act;
let root: Root | null;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

beforeEach(async () => {
	({ teardown } = installDom({ ResizeObserver: NoResize, WebSocket: FakeCore }));
	replaceDesks([{ id: "local", name: "This computer", kind: "local", origin: "ws://core", token: "t" }]);
	act = (await import("react")).act;
	const { createRoot } = await import("react-dom/client");
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});
afterEach(async () => {
	await act(async () => {
		root?.unmount();
		root = null;
	});
	replaceDesks([]);
	await teardown();
});

/** Lets the hello, the views, `welcome` and Settings' lazy module land. */
async function settle() {
	for (let turn = 0; turn < 8; turn++) {
		await act(async () => {
			await new Promise((resolve) => setTimeout(resolve, 5));
		});
	}
}
async function press(button: Element | null | undefined) {
	if (button === null || button === undefined) throw new Error("Nothing to press");
	await act(async () => (button as HTMLButtonElement).click());
	await settle();
}
const byWords = (selector: string, words: string) => [...container.querySelectorAll(selector)].find((node) => node.textContent === words);
const title = () => container.querySelector(".set-title")?.textContent;
const settingsRail = () => container.querySelector('nav[aria-label="Settings"]');
const teamRail = () => container.querySelector('nav[aria-label="Team"]');
const current = () => container.querySelector('.set-rail-item[aria-current="true"] span')?.textContent;

describe("Add a desk", () => {
	/* Owner, 2026-12-11: "why does add a desk close the settings menu and show the agent rail".
	 * It is a page under Settings › Desks, as Pair a relay is under Connection. */
	test("from Settings › Devices stays in settings, with the settings rail, and its way back is to Devices", async () => {
		setUp = true;
		await act(async () => root!.render(<App />));
		await settle();
		await press(container.querySelector('button[aria-label="Settings"]'));
		await press(container.querySelector(".set-rail-item"));
		expect(title()).toBe("Space");

		await press(container.querySelector('button[aria-label="Add desk"]'));
		expect(title()).toBe("Add a computer or server");
		expect(settingsRail()).not.toBeNull();
		expect(teamRail()).toBeNull();
		expect(current()).toBe("Space");
		expect(container.querySelector(".set-back")?.textContent).toBe("Space");

		await press(container.querySelector(".set-back"));
		expect(title()).toBe("Space");
		expect(settingsRail()).not.toBeNull();

		// Cancel is the same way back; another section leaves the page behind.
		await press(container.querySelector('button[aria-label="Add desk"]'));
		await press(container.querySelector(".set-back"));
		expect(title()).toBe("Space");
		await press(container.querySelector('button[aria-label="Add desk"]'));
		await press(byWords(".set-rail-item", "Tools"));
		await press(container.querySelector(".set-rail-item"));
		expect(title()).toBe("Space");
	});

	test("from the welcome opens Settings › Space with Add a desk showing, and back from settings is the welcome", async () => {
		setUp = false;
		await act(async () => root!.render(<App />));
		await settle();
		expect(container.textContent).toContain("Welcome to Hotline");
		await press(byWords("button", "Connect a server"));
		expect(title()).toBe("Add a computer or server");
		expect(settingsRail()).not.toBeNull();
		expect(current()).toBe("Space");
		await press(container.querySelector(".set-back"));
		expect(title()).toBe("Space");
		await press(container.querySelector('button[aria-label="Back to the team"]'));
		expect(container.textContent).toContain("Welcome to Hotline");
	});
});
