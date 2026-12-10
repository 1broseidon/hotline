import { afterEach, beforeEach, describe, expect, mock, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { RosterEntry, RunningSide, RunningSubagent, ScheduleEntry, ThreadSummary } from "../src/generated/contract";
import { installDom } from "./dom";

// task-437, then the menu (owner's answers, 2026-11-29): the count of the
// threads running in the session is the Threads list's Live group (George,
// 2026-11-11: the count is what runs now, so "running" is true and it agrees
// with Live). It stands on the band's menu key, and the menu lists what is
// going as a tree under the conversation, where the composer's chip and its
// panel were.

const query = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
Object.assign(globalThis, { window: { matchMedia: query } });
const real = await import("../src/voice/transcription");
mock.module("../src/voice/transcription", () => ({ ...real, hearsOnThisMac: async () => true }));
const { menuThreads } = await import("../src/menu");
const { grouped, listItems } = await import("../src/threadList");
const { withTurns } = await import("../src/dock");

const NOW = 1_000_000_000;
const persona = (id: string, name: string) => ({
	id, name, goal: "", backendId: "hotline", cwd: `/work/${id}`,
	mcpPolicy: { mode: "none" as const, serverIds: [] }, skillPolicy: { mode: "none" as const, names: [] },
	backgroundWork: false, sessionCheckpoints: [], createdAt: 0, updatedAt: 0,
});
const session = (personaId: string, state: "ready" | "thinking" = "ready") => ({
	personaId, state, contextRestored: false, models: [], modes: [], configs: [], slashCommands: [],
	capabilities: { activeInput: false, loadSession: false, resume: false, fork: false, mcpHttp: false, image: false, additionalDirectories: false },
});
type Going = { sides?: RunningSide[]; subagents?: RunningSubagent[]; workingJobs?: string[]; workingCalls?: string[] };
const entry = (going: Going = {}, state: "ready" | "thinking" = "ready", id = "ada", name = "Ada"): RosterEntry => ({
	persona: persona(id, name), session: session(id, state), waiting: false, drawing: false,
	...Object.fromEntries(Object.entries(going).filter(([, list]) => list.length > 0)),
});

const audit: RunningSubagent = { runId: "r-audit", title: "Audit side-pane thread rows", startedAt: NOW - 134_000, lastStep: "Read Dock.tsx", steps: 4 };
const fresh: RunningSubagent = { runId: "r-fresh", title: "Check the model list", startedAt: NOW - 5_000 };
const crawl: RunningSubagent = { runId: "r-crawl", title: "Crawl 12 sites", startedAt: NOW - 40_000, kind: "shell", command: "python3 crawl.py" };
const notes: RunningSide = { sideId: "s-notes", title: "Release notes", startedAt: NOW - 580_000, working: true };
const installer: RunningSide = { sideId: "s-hand", title: "Check the installer", startedAt: NOW - 1_260_000, working: true };
const idle: RunningSide = { sideId: "s-idle", title: "Pick a font", startedAt: NOW - 3_000_000, working: false };
const asking: RunningSide = { sideId: "s-ask", title: "Rotate the keys", startedAt: NOW - 90_000, working: true };
const digest: ScheduleEntry = { id: "j-digest", personaId: "ada", name: "Morning digest", kind: "loop", prompt: "Digest", every: 86_400_000, nextAt: NOW + 3_600_000 };

/** A row of `thread.list` for the teammate. */
const listed = (kind: ThreadSummary["thread"]["kind"], key: string, more: Partial<ThreadSummary> = {}): ThreadSummary => ({
	thread: { kind, key }, personaId: "ada", state: "live", startedAt: NOW - 600_000, updatedAt: NOW - 1_000, working: false, waiting: false, ...more,
});
/** What `thread.list` says for the sides and runs given, as the desk lists them. */
const listOf = (sides: RunningSide[], runs: RunningSubagent[]): ThreadSummary[] => [
	...sides.map((side) => listed("side", side.sideId, { title: side.title, startedAt: side.startedAt, ...(side === installer ? { opener: { personaId: "mack", name: "Mack" } } : {}), ...(side === asking ? { waiting: true } : {}) })),
	...runs.map((run) => listed("run", run.runId, { title: run.title, startedAt: run.startedAt, ...(run.kind === "shell" ? { runKind: "shell" as const } : {}) })),
];
const names: Record<string, string> = { ada: "Ada", lou: "Lou", mack: "Mack" };
/** The menu's tree for the teammate: what runs, from the same rows the Threads list reads. */
const treeOf = (row: RosterEntry, rows: ThreadSummary[], jobs: ScheduleEntry[] = []) => {
	const turned = withTurns(rows, [row], "ada");
	const items = listItems({ rows: turned, runs: row.subagents ?? [], jobs, asides: [], listedFor: "ada", nameOf: (id) => names[id], personName: "", now: NOW });
	return menuThreads({ items, rows: turned, current: null, now: NOW, cap: 99 });
};
/** What the key counts: the tree's rows with a turn running, as the Live group lists them. */
const liveOf = (row: RosterEntry, rows: ThreadSummary[], jobs: ScheduleEntry[] = []) => treeOf(row, rows, jobs).rows.filter((one) => one.live);
/** The Threads list's Live group, as the pane draws it from the same rows (ThreadList: listItems, then grouped). */
const liveGroup = (row: RosterEntry, rows: ThreadSummary[], jobs: ScheduleEntry[] = []) =>
	grouped(listItems({ rows: withTurns(rows, [row], "ada"), runs: row.subagents ?? [], jobs, asides: [], listedFor: "ada", nameOf: (id) => names[id], personName: "", now: NOW }), NOW, true).live;

/** Everything a teammate can have going: what runs, what rests, what waits and what has ended. */
function busyAda() {
	const row = entry({ sides: [notes, installer, idle, asking], subagents: [audit, fresh, crawl], workingJobs: ["j-digest"], workingCalls: ["c-1"] }, "thinking");
	const rows = [
		...listOf([notes, installer, idle, asking], [audit, fresh, crawl]),
		listed("call", "c-1", { title: "Standup", startedAt: NOW - 300_000 }),
		listed("job", "j-digest"),
		listed("pair", "ada~lou", { working: true }),
		listed("pair", "ada~mack"),
		listed("run", "r-old", { title: "Earlier audit", state: "closed", end: "done" }),
	];
	return { row, rows, jobs: [digest] };
}

describe("task-437 the count", () => {
	test("is 0 with nothing running: an open work thread at rest and a thread that has ended are not counted", () => {
		const row = entry({ sides: [idle] });
		const rows = [...listOf([idle], []), listed("run", "r-old", { title: "Earlier audit", state: "closed", end: "done" })];
		expect(treeOf(row, rows).running).toBe(0);
		expect(treeOf(entry(), []).running).toBe(0);
	});

	test("says the same number as the Threads list's Live group, row for row", () => {
		for (const [row, rows, jobs] of [
			[entry({ subagents: [audit] }), listOf([], [audit]), []],
			[entry({ sides: [installer, idle], subagents: [audit] }), listOf([installer, idle], [audit]), []],
			[busyAda().row, busyAda().rows, busyAda().jobs],
		] as const) {
			const live = liveOf(row, [...rows], [...jobs]);
			const group = liveGroup(row, [...rows], [...jobs]);
			expect(treeOf(row, [...rows], [...jobs]).running).toBe(group.length);
			expect(live.map((one) => one.key)).toEqual(group.map((item) => item.id));
		}
		expect(treeOf(busyAda().row, busyAda().rows, busyAda().jobs).running).toBe(7);
	});

	test("the tree lists what runs now and what waits on the person, each with its kind and state, never what rests or ended", () => {
		const { row, rows, jobs } = busyAda();
		const tree = treeOf(row, rows, jobs);
		const byKey = Object.fromEntries(tree.rows.map((one) => [one.key, one]));
		expect(Object.fromEntries(tree.rows.filter((one) => one.key !== "side:s-notes").map((one) => [one.key, one.under]))).toEqual({
			"side:s-hand": "Handoff · Working",
			"side:s-ask": expect.stringMatching(/^Needs you · /),
			"run:r-audit": "Helper · Working",
			"run:r-fresh": "Helper · Working",
			"run:r-crawl": "Command · Working",
			"call:c-1": "Call · Working",
			"job:j-digest": "Job · Running",
		});
		expect(byKey["side:s-notes"]?.under).toMatch(/^Working · /);
		// The one waiting on the person is in amber and not counted.
		expect(byKey["side:s-ask"]).toMatchObject({ needs: true, live: false });
		expect(tree.waiting).toBe(true);
		// At rest or ended: not here.
		const keys = tree.rows.map((one) => one.key);
		for (const gone of ["side:s-idle", "pair:ada~lou", "pair:ada~mack", "run:r-old"]) expect(keys).not.toContain(gone);
		// Each opens as the list's row does.
		expect(byKey["run:r-audit"]?.open).toEqual({ thread: { kind: "run", key: "r-audit" }, title: "Audit side-pane thread rows" });
		expect(byKey["job:j-digest"]?.open).toEqual({ thread: { kind: "job", key: "j-digest" }, title: "Morning digest" });
	});

	test("a pair, kept from before the inbox, never runs, whatever an older read of the list said", () => {
		const rows = [listed("pair", "ada~lou", { withPersonaId: "lou", preview: "Is the deploy paused?" })];
		expect(liveOf(entry(), rows)).toEqual([]);
		expect(liveOf(entry(), [{ ...rows[0]!, state: "live", working: true }])).toEqual([]);
	});

	test("a job's question is in the tree and lights the key, even once the one-time job has ended", () => {
		const booked: ScheduleEntry = { id: "j-book", personaId: "ada", name: "Book the crane", kind: "schedule", prompt: "Book it", nextAt: NOW - 60_000, endedAt: NOW - 30_000 };
		const asked = [listed("job", "j-book", { state: "closed", end: "done", waiting: true })];
		const tree = treeOf(entry(), asked, [booked]);
		expect(tree.rows.map((one) => [one.key, one.under, one.needs])).toEqual([["job:j-book", "Job · Needs you", true]]);
		expect(tree.rows[0]?.open).toEqual({ thread: { kind: "job", key: "j-book" }, title: "Book the crane" });
		expect(tree.waiting).toBe(true);
		expect(tree.running).toBe(0);
		// In the Threads list it is under Needs you, where its own keys answer it.
		const items = listItems({ rows: asked, runs: [], jobs: [booked], asides: [], listedFor: "ada", nameOf: (id) => names[id], personName: "", now: NOW });
		expect(grouped(items, NOW, true).needs.map((item) => item.id)).toEqual(["job:j-book"]);
		// Answered, an ended job is not listed.
		const answered = treeOf(entry(), [{ ...asked[0]!, waiting: false }], [booked]);
		expect(answered.rows).toEqual([]);
		expect(answered.waiting).toBe(false);
	});

	test("a work thread joins the count when a turn of it starts and leaves it when the turn ends", () => {
		const rows = listOf([idle], []);
		expect(liveOf(entry({ sides: [idle] }), rows)).toEqual([]);
		expect(liveOf(entry({ sides: [{ ...idle, working: true }] }), rows).map((one) => one.under)).toEqual([expect.stringMatching(/^Working · /)]);
	});
});

let act: typeof import("react").act;
let root: Root | null;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

describe("task-437 in the conversation", () => {
	// Its own teammate: the window keeps each thread's store by desk and id for the
	// process, so an "ada" another file opened would answer with that file's socket.
	// Its own teammate: the window keeps each thread's store by desk and id for the
	// process, so an "ada" another file opened would answer with that file's socket.
	// A handoff and a subagent and a command run; a work thread rests.
	/** Whether an older core lists the thread between Nell and Lou as live, as it did while one answered the other. */
	let pairAnswering = false;
	const nell = (): RosterEntry => {
		const row = entry({ sides: [installer, idle], subagents: [audit, crawl] }, "thinking", "nell", "Nell");
		return { ...row, session: { ...row.session, planUsage: { at: NOW, windows: [{ kind: "seven_day", usedPercent: 42, status: "allowed" }] } } };
	};
	const nellsList = (): ThreadSummary[] => [
		...listOf([installer, idle], [audit, crawl]).map((row) => ({ ...row, personaId: "nell" })),
		// The thread between Nell and Lou, as `thread.list` says it: live only while an ask of it is answered.
		listed("pair", "lou~nell", { personaId: "nell", withPersonaId: "lou", withName: "Lou", state: pairAnswering ? "live" : "parked", working: pairAnswering, preview: "Is the nightly deploy paused?" }),
	];

	class FakeCore {
		static readonly OPEN = 1;
		/** The teammate's threads, as `thread.list` says them, have reached the window. */
		static listDelivered = false;
		/** How many times the window asked for the list. */
		static listReads = 0;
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
				const target = JSON.stringify(frame["sub"]);
				reply({ id, ok: true });
				reply({ sub: id, snapshot: target.includes('"roster"') ? [nell()] : [] });
				return;
			}
			if (frame["cmd"] === "client.hello") reply({ id, ok: true, result: { capabilities: ["threads", "threads2"] } });
			else if (frame["cmd"] === "thread.list") {
				FakeCore.listReads += 1;
				setTimeout(() => {
					this.onmessage?.({ data: JSON.stringify({ id, ok: true, result: nellsList() }) });
					FakeCore.listDelivered = true;
				}, 0);
			} else if (frame["cmd"] === "aside.list") reply({ id, ok: true, result: [] });
			else reply({ id, ok: false, error: "Not in this test." });
		}
		close() {
			if (this.readyState === 3) return;
			this.readyState = 3;
			this.onclose?.();
		}
	}

	beforeEach(async () => {
		FakeCore.listDelivered = false;
		FakeCore.listReads = 0;
		pairAnswering = false;
		const installed = installDom({ ResizeObserver: NoResize, WebSocket: FakeCore, requestAnimationFrame: () => 0, cancelAnimationFrame: () => {} });
		teardown = installed.teardown;
		// The pane puts focus back on an element when it closes.
		Object.assign(globalThis, { HTMLElement: installed.dom.HTMLElement });
		const { replaceDesks } = await import("../src/desks");
		replaceDesks([{ id: "local", name: "This computer", kind: "local", origin: "ws://core", token: "t" }]);
		act = (await import("react")).act;
		const { createRoot } = await import("react-dom/client");
		container = document.createElement("div");
		document.body.append(container);
		root = createRoot(container);
	});
	afterEach(async () => {
		await act(async () => root?.unmount());
		root = null;
		const { replaceDesks } = await import("../src/desks");
		replaceDesks([]);
		Reflect.deleteProperty(globalThis, "HTMLElement");
		await teardown();
	});

	async function settle() {
		for (let turn = 0; turn < 8; turn++) await act(async () => void (await new Promise((resolve) => setTimeout(resolve, 5))));
	}
	/** Until what the core sent has been drawn: the tape is asked for once the socket is open, after the roster. */
	async function until(drawn: () => boolean, what: string) {
		for (let turn = 0; turn < 400 && !drawn(); turn++) await act(async () => void (await new Promise((resolve) => setTimeout(resolve, 5))));
		if (!drawn()) throw new Error(`Never drawn: ${what}`);
	}

	async function openNell() {
		const { App } = await import("../src/App");
		await act(async () => root!.render(<App />));
		await settle();
		await act(async () => container.querySelector<HTMLButtonElement>('[data-teammate-row][aria-label^="Nell"]')!.click());
		// What runs is the Threads list's word, asked for once the socket is open, after the roster.
		await until(() => FakeCore.listDelivered, "the teammate's threads");
		await settle();
	}
	const key = () => container.querySelector<HTMLButtonElement>(".menu-key-host > button.menu-key");
	const press = async (element: Element | null | undefined) => {
		if (element == null) throw new Error(`Not drawn: ${container.innerHTML.slice(0, 400)}`);
		await act(async () => void element.dispatchEvent(new window.MouseEvent("click", { bubbles: true, detail: 1 })));
		await settle();
	};
	const treeRows = () => [...container.querySelectorAll<HTMLButtonElement>("#conversation-menu .menu-tree button.menu-row[data-kid]:not([data-quiet])")];
	const pressEscape = async () => {
		await act(async () => void document.body.dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
		await settle();
	};

	test("the band's key carries the count, the composer has no chip, and the menu's tree opens a thread in the conversation's place", async () => {
		await openNell();
		expect(container.querySelector(".composer-corner, button.composer-threads")).toBeNull();
		// The work thread at rest is not counted.
		expect(key()?.querySelector(".menu-key-count")?.textContent).toBe("3");
		expect(key()?.getAttribute("aria-label")).toBe("Menu, 3 threads running");
		await press(key());
		expect(key()?.getAttribute("aria-expanded")).toBe("true");
		expect(treeRows().map((row) => [row.querySelector(".menu-row-title")?.textContent, row.querySelector(".menu-row-under")?.textContent])).toEqual([
			["Check the installer", "Handoff · Working"],
			["Audit side-pane thread rows", "Helper · Working"],
			["Crawl 12 sites", "Command · Working"],
		]);
		await press(treeRows()[1]);
		expect(container.querySelector(".conversation")).toBeNull();
		expect(container.querySelector(".thread-place .run-pane")?.getAttribute("aria-label")).toBe("Helper of Nell: Audit side-pane thread rows");
		// The menu stays, and says where the person is.
		expect(treeRows()[1]?.getAttribute("aria-current")).toBe("page");
		// The command opens in its place too.
		await press(treeRows()[2]);
		expect(container.querySelector(".thread-place [aria-label^='Command'], .thread-place .run-pane")).not.toBeNull();
		// The conversation comes back the same way: its row, one press.
		await press([...container.querySelectorAll<HTMLButtonElement>("#conversation-menu button.menu-row")].find((row) => row.textContent?.startsWith("Conversation")));
		expect(container.querySelector(".conversation")).not.toBeNull();
		expect(container.querySelector(".thread-place")).toBeNull();
	});

	test("Escape steps back one thing at a time: a page to the menu, the menu away, a thread to the conversation", async () => {
		await openNell();
		await press(key());
		await press(treeRows()[1]);
		await press([...container.querySelectorAll<HTMLButtonElement>("#conversation-menu button.menu-row")].find((row) => row.textContent?.startsWith("Settings")));
		expect(container.querySelector("#conversation-menu .menu-page")?.getAttribute("aria-label")).toBe("Nell's settings");
		await pressEscape();
		expect(container.querySelector("#conversation-menu .menu-page")).toBeNull();
		expect(container.querySelector("#conversation-menu .menu-tree")).not.toBeNull();
		await pressEscape();
		expect(container.querySelector("#conversation-menu")).toBeNull();
		expect(container.querySelector(".thread-place")).not.toBeNull();
		await pressEscape();
		expect(container.querySelector(".thread-place")).toBeNull();
		expect(container.querySelector(".conversation")).not.toBeNull();
	});

	test("the Agent row opens straight on the agent in use; Change agent is the list of agents, Back there the agent again, and Back on the agent the menu, by key or by Escape", async () => {
		await openNell();
		await press(key());
		const agentRow = [...container.querySelectorAll<HTMLButtonElement>("#conversation-menu .menu-foot button.menu-row")].find((row) => row.textContent?.startsWith("Agent"));
		await press(agentRow);
		const page = () => container.querySelector("#conversation-menu .menu-page")?.getAttribute("aria-label");
		const back = () => container.querySelector("#conversation-menu .menu-back");
		expect(page()).toBe("Hotline Agent");
		expect(container.querySelector("#conversation-menu .state-line")?.textContent).toBe("In use");
		expect(back()?.getAttribute("aria-label")).toBe("Back to the menu");
		// Change agent at the page's foot is the one way to the list.
		await press(container.querySelector("#conversation-menu .model-change"));
		expect(page()).toBe("Nell's agents");
		expect(container.querySelector("#conversation-menu .agent-row[data-in-use] .menu-row-title")?.textContent).toBe("Hotline Agent");
		// Back from the list is the agent's page, by its key or by Escape.
		expect(back()?.getAttribute("aria-label")).toBe("Back to the agent");
		await press(back());
		expect(page()).toBe("Hotline Agent");
		await press(container.querySelector("#conversation-menu .model-change"));
		await pressEscape();
		expect(page()).toBe("Hotline Agent");
		// The agent in use opens its page again from its row.
		await press(container.querySelector("#conversation-menu .model-change"));
		await press(container.querySelector("#conversation-menu .agent-row[data-in-use]"));
		expect(page()).toBe("Hotline Agent");
		// Back on the agent's page is the menu's main page, never the list.
		await press(back());
		expect(container.querySelector("#conversation-menu .menu-page")).toBeNull();
		expect(container.querySelector("#conversation-menu .menu-tree")).not.toBeNull();
		await press(agentRow && [...container.querySelectorAll<HTMLButtonElement>("#conversation-menu .menu-foot button.menu-row")].find((row) => row.textContent?.startsWith("Agent")));
		await pressEscape();
		expect(container.querySelector("#conversation-menu .menu-page")).toBeNull();
	});

	test("the key stays in place as the menu opens and closes: one element in the corner, over no band, its lines an X while open", async () => {
		await openNell();
		const closed = key()!;
		expect(container.querySelectorAll("button.menu-key")).toHaveLength(1);
		// Drawn once beside the conversation and the menu, in neither one's band.
		expect(closed.closest(".band, .conversation, #conversation-menu")).toBeNull();
		expect(closed.getAttribute("aria-expanded")).toBe("false");
		expect(closed.title).toBe("Show menu");
		expect(closed.querySelectorAll(".menu-mark")).toHaveLength(3);
		await press(closed);
		expect(container.querySelector("#conversation-menu")).not.toBeNull();
		// The same element, not a new one in the menu's band: the lines fold into an X on it.
		expect(key()).toBe(closed);
		expect(container.querySelectorAll("button.menu-key")).toHaveLength(1);
		expect(container.querySelector("#conversation-menu .menu-key")).toBeNull();
		expect(closed.getAttribute("aria-expanded")).toBe("true");
		expect(closed.closest(".menu-key-host")?.hasAttribute("data-menu-open")).toBe(true);
		expect(closed.title).toBe("Hide menu");
		// The count stays drawn, folded away by the open key (index.css), to come back as it closes.
		expect(closed.querySelector(".menu-key-count")?.textContent).toBe("3");
		// A thread in the conversation's place and a page of the menu keep it too.
		await press(treeRows()[0]);
		await press([...container.querySelectorAll<HTMLButtonElement>("#conversation-menu button.menu-row")].find((row) => row.textContent?.startsWith("Settings")));
		expect(container.querySelector("#conversation-menu .menu-page")).not.toBeNull();
		expect(key()).toBe(closed);
		await press(closed);
		expect(container.querySelector("#conversation-menu")).toBeNull();
		expect(key()).toBe(closed);
		expect(closed.getAttribute("aria-expanded")).toBe("false");
		expect(closed.closest(".menu-key-host")?.hasAttribute("data-menu-open")).toBe(false);
	});

	test("on a wide window the menu stays open until it is closed, and the window remembers", async () => {
		await openNell();
		expect(container.querySelector("#conversation-menu")).toBeNull();
		await press(key());
		expect(localStorage.getItem("hotline.menu.open")).toBe("1");
		// Picking a thread keeps it open beside the thread.
		await press(treeRows()[0]);
		expect(container.querySelector("#conversation-menu")).not.toBeNull();
		// The next window opens with it.
		await act(async () => root!.unmount());
		const { createRoot } = await import("react-dom/client");
		root = createRoot(container);
		await openNell();
		expect(container.querySelector("#conversation-menu")).not.toBeNull();
		await press(key());
		expect(container.querySelector("#conversation-menu")).toBeNull();
		expect(localStorage.getItem("hotline.menu.open")).toBe("0");
	});

	test("says the same number as All threads' Live chip (the list says its counts once, on the chips)", async () => {
		await openNell();
		await press(key());
		await press([...container.querySelectorAll<HTMLButtonElement>("#conversation-menu button.menu-row")].find((row) => row.textContent?.startsWith("All threads")));
		await until(() => container.querySelector("#conversation-menu .list-group") !== null, "the Threads list");
		const live = [...container.querySelectorAll("#conversation-menu .list-chips button")].find((chip) => chip.textContent?.startsWith("Live"));
		expect(live?.querySelector(".list-count")?.textContent).toBe("3");
		expect(key()?.querySelector(".menu-key-count")?.textContent).toBe("3");
	});

	test("a work thread at rest is reached from All threads, and opens in the conversation's place with its field", async () => {
		// desk-threads, decisions 4 and 5 (George, 2026-11-12).
		await openNell();
		expect(container.querySelector('[aria-label^="Side thread"]')).toBeNull();
		await press(key());
		expect(treeRows().some((row) => row.textContent?.includes("Pick a font"))).toBe(false);
		await press([...container.querySelectorAll<HTMLButtonElement>("#conversation-menu button.menu-row")].find((row) => row.textContent?.startsWith("All threads")));
		await until(() => container.querySelector("#conversation-menu .list-group") !== null, "the Threads list");
		const fold = container.querySelector<HTMLButtonElement>("#conversation-menu .list-fold");
		if (fold !== null) await press(fold);
		await until(() => container.querySelector('#conversation-menu .list-row[data-thread="side:s-idle"]') !== null, "the work thread at rest in the list");
		await press(container.querySelector('#conversation-menu .list-row[data-thread="side:s-idle"]'));
		expect(container.querySelector(".thread-place textarea")).not.toBeNull();
		// The page it was opened from stays in the menu.
		expect(container.querySelector("#conversation-menu .menu-page")?.getAttribute("aria-label")).toBe("Nell's threads");
	});

	test("the working slot opens the running turn's path as a page of the menu, and pressed again goes back to the menu (epic-42)", async () => {
		const { App } = await import("../src/App");
		await act(async () => root!.render(<App />));
		await settle();
		await act(async () => container.querySelector<HTMLButtonElement>('[data-teammate-row][aria-label^="Nell"]')!.click());
		await until(() => container.querySelector(".status-row button.status-pill-key") !== null, "the working slot");
		const slot = () => container.querySelector<HTMLButtonElement>(".status-row button.status-pill-key")!;
		expect(slot().textContent).toBe("");
		expect(slot().getAttribute("aria-expanded")).toBe("false");
		// The pill stands in its row over the box; Stop stays in the box, and the box keeps one row.
		const composer = container.querySelector(".composer")!;
		expect(slot().closest(".status-row")?.nextElementSibling?.contains(composer)).toBe(true);
		expect(composer.querySelector('[aria-label="Interrupt"]')).not.toBeNull();
		expect(composer.querySelector(".glyph")).toBeNull();
		expect(container.querySelector(".status-pill-stop")).toBeNull();
		await press(slot());
		await until(() => container.querySelector('#conversation-menu [aria-label="Nell\'s work"]') !== null, "the path in the menu");
		expect(slot().getAttribute("aria-expanded")).toBe("true");
		expect(container.querySelector(".composer textarea")).not.toBeNull();
		await press(slot());
		await until(() => container.querySelector('#conversation-menu [aria-label="Nell\'s work"]') === null, "the path closed");
		expect(slot().getAttribute("aria-expanded")).toBe("false");
	});

	test("a conversation two teammates had before the inbox never joins the count, whatever an older list says of it", async () => {
		// An older core lists the pair live while one of the two answers the other.
		pairAnswering = true;
		await openNell();
		expect(key()?.querySelector(".menu-key-count")?.textContent).toBe("3");
		await press(key());
		expect(treeRows().some((row) => row.textContent?.includes("Lou"))).toBe(false);
	});

	test("the band's pill names who this is and opens the teammate's Settings page, the menu closed or open", async () => {
		await openNell();
		const pill = () => container.querySelector<HTMLButtonElement>(".band button.name-pill")!;
		const settings = () => container.querySelector("#conversation-menu .menu-page")?.getAttribute("aria-label");
		expect(pill().querySelector(".name-pill-title")?.textContent).toBe("Nell");
		const band = pill().closest(".conversation .band-float")!;
		expect([...band.querySelectorAll("button")]).toEqual([pill()]);
		expect(band.querySelector('[aria-label="Plan usage"]')).toBeNull();
		// The band says the name once, in the pill.
		expect([...container.querySelectorAll(".conversation .band *")].filter((one) => one.children.length === 0 && one.textContent === "Nell")).toHaveLength(1);
		expect(pill().title).toBe("Settings");
		expect(pill().hasAttribute("aria-expanded")).toBe(false);
		// Closed, the menu opens straight on Settings.
		await press(pill());
		expect(settings()).toBe("Nell's settings");
		expect(key()?.getAttribute("aria-expanded")).toBe("true");
		// Pressed again on Settings it stays.
		await press(pill());
		expect(settings()).toBe("Nell's settings");
		// Open on the menu's root, it goes to Settings.
		await press(container.querySelector("#conversation-menu .menu-back"));
		expect(container.querySelector("#conversation-menu .menu-tree")).not.toBeNull();
		expect(container.querySelector('#conversation-menu [aria-label="Week 42%"]')).not.toBeNull();
		await press(pill());
		expect(settings()).toBe("Nell's settings");
		// Open on another page, it goes to Settings.
		await press(container.querySelector("#conversation-menu .menu-back"));
		await press([...container.querySelectorAll<HTMLButtonElement>("#conversation-menu button.menu-row")].find((row) => row.textContent?.startsWith("All threads")));
		expect(settings()).toBe("Nell's threads");
		await press(pill());
		expect(settings()).toBe("Nell's settings");
		// Closed by Escape from Settings, the pill opens it on Settings again.
		await pressEscape();
		await press(key());
		expect(container.querySelector("#conversation-menu")).toBeNull();
		await press(pill());
		expect(settings()).toBe("Nell's settings");
		// On a page under Settings, it goes to Settings' first page.
		await press(container.querySelector('#conversation-menu li[data-section="folders"] > button'));
		expect(settings()).toBe("Nell's folders");
		await press(pill());
		expect(settings()).toBe("Nell's settings");
	});

	test("on a page under Settings, Escape steps back to Settings' first page, and the Teammate chord goes there too", async () => {
		await openNell();
		const settings = () => container.querySelector("#conversation-menu .menu-page")?.getAttribute("aria-label");
		const chord = async () => {
			// The Teammate chord: the platform's modifier with I.
			const { platform } = await import("../src/native");
			const mac = platform() === "macos";
			// One press is one action within 120ms (takeChord), as the menu bar and the window both hear it.
			await new Promise((resolve) => setTimeout(resolve, 150));
			await act(async () => void window.dispatchEvent(new window.KeyboardEvent("keydown", { key: "i", code: "KeyI", metaKey: mac, ctrlKey: !mac, bubbles: true })));
			await settle();
		};
		await press(key());
		await press([...container.querySelectorAll<HTMLButtonElement>("#conversation-menu button.menu-row")].find((row) => row.textContent?.startsWith("Settings")));
		await press(container.querySelector('#conversation-menu li[data-section="tools"] > button'));
		expect(settings()).toBe("Nell's tools");
		await pressEscape();
		expect(settings()).toBe("Nell's settings");
		await pressEscape();
		expect(container.querySelector("#conversation-menu .menu-page")).toBeNull();
		expect(container.querySelector("#conversation-menu .menu-tree")).not.toBeNull();
		// The chord on a page under Settings goes to its first page; on the first page it closes Settings, back to the menu.
		await press([...container.querySelectorAll<HTMLButtonElement>("#conversation-menu button.menu-row")].find((row) => row.textContent?.startsWith("Settings")));
		await press(container.querySelector('#conversation-menu li[data-section="secrets"] > button'));
		expect(settings()).toBe("Nell's secrets");
		await chord();
		expect(settings()).toBe("Nell's settings");
		await chord();
		expect(container.querySelector("#conversation-menu .menu-page")).toBeNull();
		expect(container.querySelector("#conversation-menu .menu-tree")).not.toBeNull();
	});

	test("in a thread the pill is a crumb, its teammate the way back to the conversation", async () => {
		await openNell();
		await press(key());
		await press(treeRows()[0]);
		const crumb = () => container.querySelector<HTMLElement>(".thread-place .band .name-crumb")!;
		expect(container.querySelector(".thread-place .band .band-zone-left button")).toBeNull();
		expect(crumb().querySelector(".name-crumb-name")?.textContent).toBe("Nell");
		expect(crumb().querySelector(".name-crumb-title")?.textContent).toBe("Check the installer");
		expect(crumb().querySelector(".name-crumb-standing")?.textContent).toBe("Working");
		await press(crumb().querySelector('button[aria-label="Back to conversation"]'));
		expect(container.querySelector(".thread-place")).toBeNull();
		expect(container.querySelector(".conversation")).not.toBeNull();
	});
});