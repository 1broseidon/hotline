import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { ComputerPlace, Persona, SessionInfo } from "../src/generated/contract";
import { installDom } from "./dom";

Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
// The system dialog: the line it was asked with, and what the person answers.
const asked: string[] = [];
let answer = true;
const { SettingsPage } = await import("../src/components/teammate/Pages");
const { wire } = await import("../src/wire");
const { replaceDesks } = await import("../src/desks");

const session: SessionInfo = {
	personaId: "kit", state: "idle", contextRestored: false, models: [], modes: [], configs: [], slashCommands: [],
	capabilities: { activeInput: false, loadSession: false, resume: false, fork: false, mcpHttp: false, image: false, additionalDirectories: false },
};
const kit = (computer?: Persona["computer"]): Persona => ({
	id: "kit", name: "Kit", goal: "", backendId: "hotline", cwd: "/work/kit",
	mcpPolicy: { mode: "none", serverIds: [] }, skillPolicy: { mode: "none", names: [] },
	backgroundWork: false, sessionCheckpoints: [], createdAt: 1, updatedAt: 1,
	...(computer ? { computer } : {}),
});
const desk = (id: string, name: string, state: ComputerPlace["desks"][number]["state"], files = false) => ({ id, name, admission: `admit-${id}`, state, files });
/** Kit lives on the MacBook; the Studio and the Mini can run its computer, and the Tower keeps old files and is offline. */
const space = (over: Partial<ComputerPlace> = {}): ComputerPlace => ({
	space: "DFAM", root: "root", here: "macbook", workload: null, chosen: null, on: "macbook", reason: null,
	desks: [desk("macbook", "MacBook Pro", "available", true), desk("studio", "Mac Studio", "available"), desk("mini", "Mini", "available")],
	...over,
});

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

type Call = { cmd: string; params: Record<string, unknown> };
let calls: Call[];
let place: ComputerPlace | null;
let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let restores: (() => void)[];
let teardown: () => Promise<void>;

beforeEach(async () => {
	restores = [];
	({ teardown } = installDom({ ResizeObserver: NoResize }));
	replaceDesks([{ id: "local", name: "This computer", kind: "local", origin: "", token: "" }]);
	calls = [];
	asked.length = 0;
	answer = true;
	place = space();
	const command = spyOn(wire, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
		calls.push({ cmd, params });
		if (cmd === "spaces.placement") {
			if (place === null) throw new Error("The Space or its members changed.");
			return place;
		}
		if (cmd === "spaces.place" || cmd === "persona.update") return { persona: kit(), allowedSenders: null };
		if (cmd === "computer.status") return { state: "stopped" };
		if (cmd === "computer.capacity") return { runtime: "docker", cpus: 8, memoryBytes: 16 * 1024 ** 3, source: "runtime" };
		throw new Error(`Not in this test: ${cmd}`);
	}) as typeof wire.command);
	restores.push(() => command.mockRestore());
	const dialog = spyOn(await import("@tauri-apps/plugin-dialog"), "ask").mockImplementation(async (line: string) => {
		asked.push(line);
		return answer;
	});
	restores.push(() => dialog.mockRestore());
	act = (await import("react")).act;
	const { createRoot } = await import("react-dom/client");
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	replaceDesks([]);
	for (const restore of restores.reverse()) restore();
	await teardown();
});

async function open(who: Persona) {
	await act(async () => {
		root.render(<SettingsPage section="computer" persona={who} session={session} jobs={[]} roster={[]} />);
	});
}
const picker = () => container.querySelector<HTMLButtonElement>('button[aria-label="Where Kit’s computer runs"]');
const items = () => [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')];
async function choose(name: string) {
	await act(async () => picker()!.click());
	const item = items().find((one) => one.textContent?.startsWith(name));
	if (!item) throw new Error(`No ${name} among ${items().map((one) => one.textContent).join(", ")}`);
	await act(async () => item.click());
}
const placed = () => calls.filter((call) => call.cmd === "spaces.place").map((call) => call.params);
const hint = () => container.querySelector(".grouped .group-hint")?.textContent;

test("with no other desk to run on, the page is as it is for one desk: no row, and the switch is the teammate's own change", async () => {
	place = space({ desks: [desk("macbook", "MacBook Pro", "available", true)] });
	await open(kit({ enabled: true }));
	expect(picker()).toBeNull();
	expect(container.textContent).not.toContain("Runs on");
	// And in no Space at all the desk has no place to say.
	place = null;
	await open(kit());
	expect(picker()).toBeNull();
	const power = container.querySelector<HTMLInputElement>("input.switch")!;
	await act(async () => power.click());
	expect(placed()).toHaveLength(0);
	expect(calls.find((call) => call.cmd === "persona.update")?.params).toEqual({ id: "kit", patch: { computer: { enabled: true } } });
});

test("the row follows the switch and stands on Automatic, saying where the computer is", async () => {
	await open(kit({ enabled: true }));
	const rows = [...container.querySelectorAll(".grouped")[0]!.querySelectorAll(".group-row-title")].map((one) => one.textContent);
	expect(rows.slice(0, 2)).toEqual(["A computer of its own", "Runs on"]);
	expect(picker()?.textContent).toBe("Automatic");
	expect(hint()).toBe("On this browser.");
	// Asked once when the page opened, and not again while it stays open.
	expect(calls.filter((call) => call.cmd === "spaces.placement")).toHaveLength(1);
});

test("the picker lists Automatic, then its own desk, then each desk that can run it, and a desk that cannot only when it keeps its files", async () => {
	place = space({
		workload: "disk", chosen: null, on: "tower", reason: "Waiting for the assigned desk to reconnect. Its computer will stay there.",
		desks: [desk("macbook", "MacBook Pro", "available"), desk("studio", "Mac Studio", "available"), desk("tower", "Tower", "offline", true)],
	});
	await open(kit({ enabled: true, workload: "disk" }));
	await act(async () => picker()!.click());
	expect(items().map((one) => [one.textContent, one.getAttribute("aria-disabled")])).toEqual([
		["AutomaticIts own desk first, then the quickest to reach", null],
		["MacBook ProThis desk", null],
		["Mac Studio", null],
		["TowerOffline", "true"],
	]);
	// A host that is away takes the line under the row, by the name this window knows it by.
	expect(hint()).toBe("Waiting for Tower to reconnect. Its computer stays there.");
	expect(container.querySelector(".grouped .group-hint")?.className).toContain("text-danger");
});

test("a desk chosen by hand is what the picker shows, and the line says where the files are", async () => {
	place = space({ workload: "disk", chosen: "studio", on: "studio", desks: [desk("macbook", "MacBook Pro", "available"), desk("studio", "Mac Studio", "inUse", true), desk("mini", "Mini", "available")] });
	await open(kit({ enabled: true, workload: "disk" }));
	expect(picker()?.textContent).toBe("Mac Studio");
	// On another desk it is that desk's standard computer: no size or folders to set here, and one line says so.
	expect(hint()).toBe("On Mac Studio now. Its files are kept there. It has 2 CPUs and 4 GB of memory, and no mounted folders.");
	expect(container.textContent).not.toContain("Mounted folders");
	expect(container.querySelectorAll(".group-hint")).toHaveLength(1);
});

test("changing desk asks first in one line, and declining sends nothing", async () => {
	place = space({ workload: "disk", chosen: "studio", on: "studio", desks: [desk("macbook", "MacBook Pro", "available"), desk("studio", "Mac Studio", "inUse", true), desk("mini", "Mini", "available")] });
	await open(kit({ enabled: true, workload: "disk" }));
	answer = false;
	await choose("Mini");
	expect(asked).toEqual(["Kit’s computer will start fresh on Mini. Its files stay on Mac Studio."]);
	expect(placed()).toHaveLength(0);
	answer = true;
	await choose("Mini");
	expect(placed()).toEqual([{ root: "root", personaId: "kit", enabled: true, workload: "disk", pin: { desk: "mini", admission: "admit-mini" }, here: false }]);
	// Its own desk is its own computer again, chosen by hand.
	await choose("MacBook Pro");
	expect(asked.at(-1)).toBe("Kit’s computer will start fresh on MacBook Pro. Its files stay on Mac Studio.");
	expect(placed().at(-1)).toEqual({ root: "root", personaId: "kit", enabled: true, workload: "disk", here: true });
	// The place is read again after each choice sent.
	expect(calls.filter((call) => call.cmd === "spaces.placement")).toHaveLength(3);
});

test("going back to a desk that keeps earlier files says so, and Automatic moves nothing and asks nothing", async () => {
	place = space({ workload: "disk", chosen: "studio", on: "studio", desks: [desk("macbook", "MacBook Pro", "available"), desk("studio", "Mac Studio", "inUse", true), desk("mini", "Mini", "available", true)] });
	await open(kit({ enabled: true, workload: "disk" }));
	await choose("Mini");
	expect(asked).toEqual(["Kit’s computer will run on Mini again, with the files it left there. Its files on Mac Studio stay there."]);
	await choose("Automatic");
	expect(asked).toHaveLength(1);
	expect(placed().at(-1)).toEqual({ root: "root", personaId: "kit", enabled: true, workload: "disk", here: false });
});

test("turning a computer on where another desk could run it leaves where to the desk", async () => {
	await open(kit());
	expect(picker()).toBeNull();
	const power = container.querySelector<HTMLInputElement>("input.switch")!;
	await act(async () => power.click());
	expect(placed()).toEqual([{ root: "root", personaId: "kit", enabled: true, here: false }]);
	expect(calls.some((call) => call.cmd === "persona.update")).toBe(false);
});
