import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { ComputerStatus } from "../src/generated/contract";
import { installDom } from "./dom";

Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { ComputerRows } = await import("../src/components/teammate/ComputerRows");
const { wire } = await import("../src/wire");

let calls: string[];
let status: ComputerStatus;
let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let restores: (() => void)[];
let teardown: () => Promise<void>;

beforeEach(async () => {
	restores = [];
	({ teardown } = installDom());
	calls = [];
	const command = spyOn(wire, "command").mockImplementation((async (cmd: string) => {
		calls.push(cmd);
		if (cmd === "computer.status") return status;
		if (cmd === "computer.capacity") return { runtime: "docker", cpus: 8, memoryBytes: 16 * 1024 ** 3, source: "runtime" };
		if (cmd === "computer.start") {
			status = { state: "running" };
			return null;
		}
		if (cmd === "computer.stop") {
			status = { state: "stopped" };
			return null;
		}
		throw new Error(`Not in this test: ${cmd}`);
	}) as typeof wire.command);
	restores.push(() => command.mockRestore());
	act = (await import("react")).act;
	const { createRoot } = await import("react-dom/client");
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	for (const restore of restores.reverse()) restore();
	await teardown();
});

const render = (enabled: boolean) =>
	act(async () => {
		root.render(<ComputerRows personaId="ada" computer={{ enabled }} disabled={false} onChange={() => {}} />);
	});
const key = (label: string) => container.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`);
const desktop = () => [...container.querySelectorAll<HTMLElement>(".group-row")].find((row) => row.textContent?.startsWith("Desktop"));

test("the desktop row starts a stopped computer and stops a running one with its key, and its page shows the rest without a fold", async () => {
	status = { state: "stopped" };
	await render(true);
	const start = key("Start the computer");
	expect(start).not.toBeNull();
	// The key stands at the end of the desktop's row, and nothing on the page folds.
	expect(start!.parentElement).toBe(desktop()!);
	expect(desktop()!.lastElementChild).toBe(start);
	expect(container.querySelector("[aria-expanded]:not([aria-label^='About'])")).toBeNull();
	// What the fold held is on the page: what the state means, the release, the size and the mounts.
	expect(container.textContent).toContain("Kept for the next start. Removing it starts over.");
	expect(container.textContent).toContain("Check now");
	for (const label of ["Size", "Mounted folders"]) expect([...container.querySelectorAll("h3.label")].map((head) => head.textContent)).toContain(label);
	await act(async () => start!.click());
	expect(calls).toContain("computer.start");
	expect(desktop()?.textContent).toContain("running");
	const stop = key("Stop the computer");
	expect(stop).not.toBeNull();
	await act(async () => stop!.click());
	expect(calls).toContain("computer.stop");
	expect(desktop()?.textContent).toContain("stopped");
});

test("a computer whose grant is off is not started from the row, but one still running can be stopped", async () => {
	status = { state: "stopped" };
	await render(false);
	expect(key("Start the computer")).toBeNull();
	status = { state: "running" };
	await act(async () => root.unmount());
	root = (await import("react-dom/client")).createRoot(container);
	await render(false);
	expect(key("Stop the computer")).not.toBeNull();
});

test("a computer stopped from the row takes the band's key with it at once, not at the next tick", async () => {
	const { useComputerViewer, computerMoved } = await import("../src/computer");
	let seen: string | undefined = "unset";
	function Band() {
		seen = useComputerViewer("ada", true);
		return null;
	}
	status = { state: "running", viewer: "http://127.0.0.1:6080/" };
	await act(async () => root.render(<Band />));
	expect(seen).toBe("http://127.0.0.1:6080/");
	status = { state: "stopped" };
	await act(async () => computerMoved("someone-else"));
	expect(seen).toBe("http://127.0.0.1:6080/");
	await act(async () => computerMoved("ada"));
	expect(seen).toBeUndefined();
});
