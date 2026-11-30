import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

// Rendering needs the shell's platform and motion preference, not a live desk.
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { shownState } = await import("../src/activity");

describe("a turn open only for its subagents", () => {
	test("reads as done, and any other turn as it is", () => {
		expect(shownState({ state: "thinking", awaitingSubagents: true })).toBe("ready");
		expect(shownState({ state: "thinking", awaitingSubagents: false })).toBe("thinking");
		expect(shownState({ state: "thinking" })).toBe("thinking");
		// The core only sets it mid-turn; a stale one never makes a stopped teammate ready.
		expect(shownState({ state: "stopped", awaitingSubagents: true })).toBe("stopped");
	});
});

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
