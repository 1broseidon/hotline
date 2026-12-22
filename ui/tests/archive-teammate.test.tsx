import { afterEach, beforeEach, describe, expect, mock, test } from "bun:test";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

// Loading the window's modules reads the platform and the media queries it
// watches from `window`, before any test has a DOM.
const query = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
Object.assign(globalThis, { window: { matchMedia: query } });

// The shell's menu is kept, to be pressed by the test.
type TeammateMenu = { onArchive(): void };
type ArchivedMenu = { onRestore(): void; onDelete(): void };
let menu: TeammateMenu | null = null;
let archivedMenu: ArchivedMenu | null = null;
let confirmed: string[] = [];
const native = await import("../src/native");
mock.module("../src/native", () => ({
	...native,
	popupTeammateMenu: async (actions: TeammateMenu) => {
		menu = actions;
	},
	popupArchivedMenu: async (actions: ArchivedMenu) => {
		archivedMenu = actions;
	},
	confirmRemove: async (name: string, desk?: string) => confirmed.push(desk === undefined ? name : `${name} on ${desk}`) > 0,
}));
const { App, DeskRoot } = await import("../src/App");
const { activeDeskId, replaceDesks, setActiveDesk } = await import("../src/desks");
const { refreshSpaces } = await import("../src/spaces");
const { archivedAgo } = await import("../src/room");

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

const DAY = 86_400_000;

const persona = (id: string) => ({
	id,
	name: id.toUpperCase(),
	goal: "",
	backendId: "hotline",
	cwd: "/work",
	mcpPolicy: { mode: "all", serverIds: [] },
	skillPolicy: { mode: "all", names: [] },
	backgroundWork: false,
	sessionCheckpoints: [],
	createdAt: 0,
	updatedAt: 0,
});

const entry = (id: string) => ({
	persona: persona(id),
	session: {
		personaId: id,
		state: "idle",
		contextRestored: false,
		models: [],
		modes: [],
		configs: [],
		slashCommands: [],
		capabilities: { activeInput: false, loadSession: false, resume: false, fork: false, mcpHttp: false, image: false, additionalDirectories: false },
	},
	waiting: false,
	drawing: false,
});

/**
 * A core with teammates A and B on its roster and C archived three weeks
 * ago. Archiving takes a teammate off the roster and stamps its record on
 * the room, and restoring does the reverse, as the desk does. The server, a
 * second desk of the same Space, has D on its roster and E archived a week ago.
 */
const SERVER = "ws://server";
const SPACE = { id: "b7c1e2d4-5f6a-4b8c-9d0e-1f2a3b4c5d6e", name: "Home" };
class FakeCore {
	static readonly OPEN = 1;
	static commands: { cmd: string; params: unknown }[] = [];
	/** The same, with the desk each was said to. */
	static heard: { desk: string; cmd: string; id: unknown }[] = [];
	static subscribed: unknown[] = [];
	readyState = 1;
	onopen: (() => void) | null = null;
	onmessage: ((message: { data: string }) => void) | null = null;
	onclose: (() => void) | null = null;
	onerror: (() => void) | null = null;
	private roster: unknown = null;
	private room: unknown = null;
	constructor(readonly url: string) {
		setTimeout(() => this.onopen?.(), 0);
	}
	private say(answer: Record<string, unknown>) {
		setTimeout(() => this.onmessage?.({ data: JSON.stringify(answer) }), 0);
	}
	send(data: string) {
		const frame = JSON.parse(data) as Record<string, unknown>;
		const id = frame["id"];
		if ("sub" in frame) {
			const target = frame["sub"];
			FakeCore.subscribed.push(target);
			this.say({ id, ok: true });
			if (target === "room") {
				this.room = id;
				const [gone, days] = this.url.startsWith(SERVER) ? ["e", 8] as const : ["c", 22] as const;
				this.say({ sub: id, snapshot: [{ kind: "persona", ...persona(gone), archivedAt: Date.now() - days * DAY }] });
			} else if ((target as { view?: string }).view === "roster") {
				this.roster = id;
				this.say({ sub: id, snapshot: this.url.startsWith(SERVER) ? [entry("d")] : [entry("a"), entry("b")] });
			} else if ((target as { threadId?: { key?: string } }).threadId?.key === "c") {
				// C was archived with a question still waiting.
				this.say({ sub: id, snapshot: [{ kind: "human_action", id: "human:q1", ts: 1, actionId: "q1", reason: "Blue or green?", question: true, status: "pending" }] });
			} else {
				this.say({ sub: id, snapshot: [] });
			}
			return;
		}
		if (!("cmd" in frame)) return;
		const params = frame["params"] as { id?: string };
		FakeCore.commands.push({ cmd: frame["cmd"] as string, params });
		FakeCore.heard.push({ desk: this.url.startsWith(SERVER) ? "server" : "local", cmd: frame["cmd"] as string, id: params.id });
		if (frame["cmd"] === "client.hello") {
			this.say({ id, ok: true, result: { capabilities: ["threads", "threads2"] } });
		} else if (frame["cmd"] === "spaces.status") {
			this.say({ id, ok: true, result: SPACE });
		} else if (frame["cmd"] === "persona.archive" && params.id !== undefined) {
			this.say({ sub: this.room, event: { kind: "persona", ...persona(params.id), archivedAt: Date.now() } });
			this.say({ sub: this.roster, removed: params.id });
			this.say({ id, ok: true, result: null });
		} else if (frame["cmd"] === "persona.restore" && params.id !== undefined) {
			this.say({ sub: this.room, event: { kind: "persona", ...persona(params.id) } });
			this.say({ id, ok: true, result: null });
			this.say({ sub: this.roster, event: entry(params.id) });
		} else if (frame["cmd"] === "persona.delete" && params.id !== undefined) {
			this.say({ sub: this.room, event: { kind: "persona", id: params.id, deleted: true } });
			this.say({ id, ok: true, result: null });
		} else {
			this.say({ id, ok: false, error: "Not in this test." });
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
	FakeCore.commands = [];
	FakeCore.heard = [];
	FakeCore.subscribed = [];
	menu = null;
	archivedMenu = null;
	confirmed = [];
	({ teardown } = installDom({ ResizeObserver: NoResize, WebSocket: FakeCore, requestAnimationFrame: () => 0, cancelAnimationFrame: () => {} }));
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

async function settle() {
	for (let turn = 0; turn < 5; turn++) {
		await act(async () => {
			await new Promise((resolve) => setTimeout(resolve, 5));
		});
	}
}

const rows = () => [...container.querySelectorAll<HTMLButtonElement>("[data-teammate-row]")].map((node) => node.getAttribute("aria-label"));
const row = (name: string) => {
	const found = [...container.querySelectorAll<HTMLButtonElement>("[data-teammate-row]")].find((node) => node.getAttribute("aria-label")?.startsWith(name));
	if (found === undefined) throw new Error(`no rail row for ${name}`);
	return found;
};
const fold = () => container.querySelector<HTMLButtonElement>(".rail-fold");
const archivedRows = () => [...container.querySelectorAll<HTMLButtonElement>("[data-archived]")];
const press = async (node: HTMLElement | null | undefined) => {
	if (node === null || node === undefined) throw new Error("nothing to press");
	await act(async () => {
		node.click();
	});
	await settle();
};

test("the rail folds the archived teammates away at its foot, with a count, until the fold is pressed", async () => {
	await act(async () => {
		root!.render(<App />);
	});
	await settle();
	expect(rows()).toEqual(["A", "B"]);
	expect(fold()?.getAttribute("aria-label")).toBe("Archived, 1");
	expect(fold()?.getAttribute("aria-expanded")).toBe("false");
	expect(archivedRows()).toHaveLength(0);
	// Closed, the fold is a row under the list, so teammates scroll above it and it covers none.
	expect(container.querySelector(".rail-list .rail-archived")).toBeNull();
	expect(container.querySelector(".rail-list")?.nextElementSibling?.querySelector(".rail-archived")).not.toBeNull();

	await press(fold());
	expect(archivedRows().map((node) => node.getAttribute("aria-label"))).toEqual(["C, archived 3 weeks ago"]);
	// Open, it is the list's last part: one list, one scroller.
	expect(container.querySelector(".rail-list")?.lastElementChild?.className).toBe("rail-archived");
	expect(container.querySelectorAll(".rail-archived")).toHaveLength(1);
	// Calm: an archived row is no teammate row, so it has no unread mark, no shortcut and no place in the badge's count.
	expect(archivedRows()[0]?.hasAttribute("data-teammate-row")).toBe(false);
});

test("Archive in the rail's menu takes a teammate off the team into the fold, and asks nothing first", async () => {
	await act(async () => {
		root!.render(<App />);
	});
	await settle();
	await press(row("A"));
	await act(async () => {
		row("A").dispatchEvent(new window.MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
	});
	await act(async () => {
		menu!.onArchive();
	});
	await settle();
	expect(FakeCore.commands.filter((one) => one.cmd.startsWith("persona."))).toEqual([{ cmd: "persona.archive", params: { id: "a" } }]);
	expect(rows()).toEqual(["B"]);
	expect(fold()?.getAttribute("aria-label")).toBe("Archived, 2");
	// Nobody is on screen in its place, and the fold stays closed.
	expect(container.querySelector("[aria-current='true']")).toBeNull();
	expect(archivedRows()).toHaveLength(0);
});

test("an archived teammate's conversation is read with one Restore bar where the message box would be, and Restore puts it back on the team, open", async () => {
	await act(async () => {
		root!.render(<App />);
	});
	await settle();
	await press(fold());
	await press(archivedRows()[0]);

	const pane = container.querySelector<HTMLElement>("section.conversation");
	expect(pane?.getAttribute("aria-label")).toBe("Archived conversation with C");
	expect(pane?.querySelector(".name-pill-words")?.textContent).toBe("CArchived 3 weeks ago");
	// Its own conversation is what is read, and there is nothing to type in.
	expect(FakeCore.subscribed).toContainEqual({ threadId: { kind: "dm", key: "c" } });
	expect(pane?.querySelector("textarea")).toBeNull();
	// The question it left waiting is its one resting line: no keys, no note, no amber card.
	expect(pane?.querySelector(".ask-settled")?.textContent).toBe("Blue or green?CNot answered");
	expect(pane?.querySelector(".card-live")).toBeNull();
	const bar = pane?.querySelector<HTMLElement>(".restore-bar");
	expect(bar?.textContent).toBe("C is archivedConversations, memory and files are kept.Restore");
	expect([...(pane?.querySelectorAll("button") ?? [])].map((node) => node.textContent)).toEqual(["Restore"]);
	expect(archivedRows()[0]?.getAttribute("aria-current")).toBe("true");

	await press(bar?.querySelector("button"));
	expect(FakeCore.commands.filter((one) => one.cmd.startsWith("persona."))).toEqual([{ cmd: "persona.restore", params: { id: "c" } }]);
	expect(rows()).toEqual(["A", "B", "C"]);
	expect(row("C").getAttribute("aria-current")).toBe("true");
	// The last archived teammate restored, the fold is gone.
	expect(fold()).toBeNull();
	expect(container.querySelector("section.conversation")?.getAttribute("aria-label")).toBe("Conversation with C");
});

test("an archived row's menu restores it without opening it, or deletes it once the person has said so", async () => {
	await act(async () => {
		root!.render(<App />);
	});
	await settle();
	await press(row("A"));
	await press(fold());
	const open = async () => {
		await act(async () => {
			archivedRows()[0]!.dispatchEvent(new window.MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
		});
	};
	await open();
	await act(async () => {
		archivedMenu!.onDelete();
	});
	await settle();
	expect(confirmed).toEqual(["C"]);
	expect(FakeCore.commands.filter((one) => one.cmd.startsWith("persona."))).toEqual([{ cmd: "persona.delete", params: { id: "c" } }]);
	expect(fold()).toBeNull();
	expect(rows()).toEqual(["A", "B"]);
	expect(row("A").getAttribute("aria-current")).toBe("true");
});

test("Restore in an archived row's menu puts it back on the team and leaves the screen where it was", async () => {
	await act(async () => {
		root!.render(<App />);
	});
	await settle();
	await press(row("A"));
	await press(fold());
	await act(async () => {
		archivedRows()[0]!.dispatchEvent(new window.MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
	});
	await act(async () => {
		archivedMenu!.onRestore();
	});
	await settle();
	expect(FakeCore.commands.filter((one) => one.cmd.startsWith("persona."))).toEqual([{ cmd: "persona.restore", params: { id: "c" } }]);
	expect(rows()).toEqual(["A", "B", "C"]);
	expect(row("A").getAttribute("aria-current")).toBe("true");
});

test("picking a teammate puts an archived conversation away", async () => {
	await act(async () => {
		root!.render(<App />);
	});
	await settle();
	await press(fold());
	await press(archivedRows()[0]);
	await press(row("B"));
	expect(container.querySelector("section.conversation")?.getAttribute("aria-label")).toBe("Conversation with B");
	expect(archivedRows()[0]?.hasAttribute("aria-current")).toBe(false);
});

describe("with another desk in the Space", () => {
	const asked = () => FakeCore.heard.filter((one) => one.cmd.startsWith("persona."));
	const labels = () => archivedRows().map((node) => node.getAttribute("aria-label"));
	const open = async () => {
		replaceDesks([
			{ id: "local", name: "This computer", kind: "local", origin: "ws://core", token: "t" },
			{ id: "server", key: "pin", name: "Server", kind: "remote", origin: SERVER, token: "t", state: "open" },
		]);
		setActiveDesk("local");
		await act(async () => {
			root!.render(<DeskRoot />);
		});
		await act(async () => refreshSpaces());
		await settle();
		await press(fold());
	};
	const menuOf = async (node: HTMLElement | undefined) => {
		await act(async () => {
			node!.dispatchEvent(new window.MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
		});
	};

	test("the fold is the Space's: every desk's archived teammates, the last archived first, each saying its computer as a teammate does", async () => {
		await open();
		expect(rows()).toEqual(["A", "B", "D · Server"]);
		expect(fold()?.getAttribute("aria-label")).toBe("Archived, 2");
		expect(labels()).toEqual(["E · Server, archived 8 days ago", "C, archived 3 weeks ago"]);
		// One archived there joins the same list at once.
		await menuOf(row("D"));
		await act(async () => {
			menu!.onArchive();
		});
		await settle();
		expect(asked()).toEqual([{ desk: "server", cmd: "persona.archive", id: "d" }]);
		expect(labels()).toEqual(["D · Server, archived today", "E · Server, archived 8 days ago", "C, archived 3 weeks ago"]);
	});

	test("its menu restores or deletes it on the desk that keeps it, and the screen stays where it was", async () => {
		await open();
		await press(row("A"));
		await menuOf(archivedRows()[0]);
		await act(async () => {
			archivedMenu!.onRestore();
		});
		await settle();
		expect(asked()).toEqual([{ desk: "server", cmd: "persona.restore", id: "e" }]);
		expect(rows()).toEqual(["A", "B", "D · Server", "E · Server"]);
		expect(labels()).toEqual(["C, archived 3 weeks ago"]);
		expect(activeDeskId()).toBe("local");
		expect(row("A").getAttribute("aria-current")).toBe("true");
	});

	test("Delete from its menu asks first and removes it there", async () => {
		await open();
		await menuOf(archivedRows()[0]);
		await act(async () => {
			archivedMenu!.onDelete();
		});
		await settle();
		expect(confirmed).toEqual(["E on Server"]);
		expect(asked()).toEqual([{ desk: "server", cmd: "persona.delete", id: "e" }]);
		expect(labels()).toEqual(["C, archived 3 weeks ago"]);
	});

	test("one kept on another desk opens there to read, and Restore puts it back on that desk, open", async () => {
		await open();
		await press(archivedRows()[0]);
		expect(activeDeskId()).toBe("server");
		const pane = container.querySelector<HTMLElement>("section.conversation");
		expect(pane?.getAttribute("aria-label")).toBe("Archived conversation with E");
		// The list is the same one, seen from there.
		expect(labels()).toEqual(["E, archived 8 days ago", "C · This computer, archived 3 weeks ago"]);
		expect(archivedRows()[0]?.getAttribute("aria-current")).toBe("true");
		await press(pane?.querySelector<HTMLElement>(".restore-bar button"));
		expect(asked()).toEqual([{ desk: "server", cmd: "persona.restore", id: "e" }]);
		expect(row("E").getAttribute("aria-current")).toBe("true");
	});
});

test("how long ago a teammate was archived is said in the largest unit that reads", () => {
	const now = 1_000 * DAY;
	const ago = (days: number) => archivedAgo(now - days * DAY, now);
	expect([0.5, 1, 3, 13, 14, 22, 59, 60, 200, 400, 800].map(ago)).toEqual([
		"today",
		"yesterday",
		"3 days ago",
		"13 days ago",
		"2 weeks ago",
		"3 weeks ago",
		"8 weeks ago",
		"2 months ago",
		"6 months ago",
		"a year ago",
		"2 years ago",
	]);
	// A clock set back never reads as the future.
	expect(archivedAgo(now + DAY, now)).toBe("today");
});
