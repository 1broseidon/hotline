import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { SessionProcess } from "../src/generated/contract";
import { installDom } from "./dom";

// Rendering needs the shell's platform and motion preference, not a live desk.
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { processLabel, shownState } = await import("../src/activity");

const server: SessionProcess = { id: "call_serve", title: "cd site && python3 -m http.server 8770", startedAt: 1, state: "running" };

describe("a running process's label", () => {
	test("is the command past its cd and its interpreter", () => {
		expect(processLabel(server.title)).toBe("http.server 8770");
		expect(processLabel("echo $$ > server.pid; exec python3 -m http.server 0")).toBe("http.server 0");
		expect(processLabel("bun run dev")).toBe("bun run dev");
		expect(processLabel(";")).toBe(";");
	});

	test("never changes the session's state", () => {
		expect(shownState({ state: "ready" })).toBe("ready");
		expect(shownState({ state: "idle" })).toBe("idle");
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
