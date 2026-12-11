import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { Attachment, Persona, RosterEntry, ScheduledJob, ScheduleEntry, SessionInfo, TranscriptEvent } from "../src/generated/contract";
import type { Wire } from "../src/wire";
import { installDom } from "./dom";

// The menu as layout D (owner's pick, 2026-12-09): the teammate, its threads,
// its next run and its last files scroll; the pages, Agent and the plan stay
// pinned at the foot. What each part says is read from what the window holds.

const query = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
Object.assign(globalThis, { window: { matchMedia: query } });
const { MENU_LEAST_ROOM, MENU_FADE, nextRun, nextWhen, paneFit, recentFiles } = await import("../src/menuNow");
const { sharedIn } = await import("../src/sharedFiles");
const { reachSummary } = await import("../src/components/teammate/summaries");
const { replaceDesks, wireFor } = await import("../src/desks");

const NOW = new Date(2026, 11, 9, 15, 0).getTime();
const file = (name: string, more: Partial<Attachment> = {}): Attachment => ({ kind: "file", name, path: `/tmp/${name}`, size: 4_800_000, mimeType: "application/pdf", ...more });
const said = (kind: "user" | "agent", id: string, ts: number, attachments: Attachment[] = []): TranscriptEvent =>
	({ kind, id, ts, text: `line ${id}`, ...(attachments.length > 0 ? { attachments } : {}) }) as TranscriptEvent;
const entry = (id: string, nextAt: number, more: Partial<ScheduleEntry> = {}): ScheduleEntry => ({ id, personaId: "goldie", name: `Job ${id}`, kind: "loop", prompt: "Brief me", nextAt, ...more });
const job = (id: string, more: Partial<ScheduledJob> = {}): ScheduledJob =>
	({ id, personaId: "goldie", kind: "loop", prompt: "Brief me", every: 86_400_000, operatorCreated: true, nextAt: NOW + 3_600_000, createdAt: 1, ...more }) as ScheduledJob;

describe("NEXT: the teammate's next run", () => {
	test("is its soonest job that will fire", () => {
		const entries = [entry("late", NOW + 9 * 3_600_000), entry("soon", NOW + 3_600_000), entry("mid", NOW + 5 * 3_600_000)];
		expect(nextRun(entries, entries.map((one) => job(one.id)), false)?.id).toBe("soon");
		expect(nextRun([], [], true)).toBeNull();
	});

	test("skips a job that ended, fired its last, or waits on a colleague's reply", () => {
		const entries = [entry("ended", NOW + 1_000, { endedAt: NOW - 1 }), entry("last", NOW + 2_000), entry("waits", NOW + 3_000, { awaiting: ["Huck"] }), entry("runs", NOW + 4_000)];
		const jobs = [job("ended"), job("last", { finalFiring: NOW - 1 }), job("waits"), job("runs")];
		expect(nextRun(entries, jobs, true)?.id).toBe("runs");
	});

	test("skips a job the teammate made while its background work is off, as Schedules says Paused", () => {
		const entries = [entry("own", NOW + 1_000), entry("mine", NOW + 2_000)];
		const jobs = [job("own", { operatorCreated: false }), job("mine", { operatorCreated: true })];
		expect(nextRun(entries, jobs, false)?.id).toBe("mine");
		expect(nextRun(entries, jobs, true)?.id).toBe("own");
		// One the room does not hold (yet) runs only with background work.
		expect(nextRun([entry("unknown", NOW + 1_000)], [], false)).toBeNull();
		expect(nextRun([entry("unknown", NOW + 1_000)], [], true)?.id).toBe("unknown");
	});

	test("says when in the plan's time words, a few of them", () => {
		const at = (day: number, hour: number, minute = 0) => new Date(2026, 11, day, hour, minute).getTime();
		expect(nextWhen(at(9, 17), NOW)).toMatch(/^Today 5pm$/i);
		expect(nextWhen(at(10, 9), NOW)).toMatch(/^Tomorrow 9am$/i);
		expect(nextWhen(at(10, 9, 30), NOW)).toMatch(/^Tomorrow 9:30am$/i);
		expect(nextWhen(at(12, 9), NOW)).toMatch(/^Sat 9am$/);
		expect(nextWhen(at(24, 9), NOW)).toMatch(/^Dec 24 9am$/);
		expect(nextWhen(NOW - 1, NOW)).toBe("Now");
		for (const day of [9, 10, 12, 24]) expect(nextWhen(at(day, 9, 30), NOW).split(" ").length).toBeLessThanOrEqual(3);
	});
});

describe("RECENT: the last files the teammate sent", () => {
	const events = [
		said("agent", "a1", 1, [file("one.pdf")]),
		said("user", "u1", 2, [file("mine.txt")]),
		said("agent", "a2", 3, [file("two.pdf"), file("three.png", { kind: "image" })]),
		said("agent", "saying:x", 4, [file("half-sent.pdf")]),
		said("agent", "a3", 5, [file("four.pptx")]),
		said("agent", "a4", 6),
	];

	test("are the newest three it sent, never the person's own nor a line still being sent", () => {
		expect(recentFiles(events).map((one) => one.file.name)).toEqual(["four.pptx", "two.pdf", "three.png"]);
		expect(recentFiles(events, 10).map((one) => one.file.name)).toEqual(["four.pptx", "two.pdf", "three.png", "one.pdf"]);
		expect(recentFiles([said("user", "u1", 1, [file("mine.txt")])])).toEqual([]);
	});

	test("are what Files and links lists for the teammate, so a press opens the same file", () => {
		const listed = sharedIn(events).files.filter((one) => one.from === "them").slice(0, 3);
		expect(recentFiles(events)).toEqual(listed);
	});
});

describe("the reach line", () => {
	const persona = (more: Partial<Persona>) => ({ id: "goldie", cwd: "/data/workspaces/goldie", backendId: "hotline", ...more });

	test("is Whole machine for Hotline Agent with it on, in Permissions' words", () => {
		expect(reachSummary(persona({ reach: "machine" }))).toBe("Whole machine");
	});

	test("is otherwise where it works, as the Folders row says it", () => {
		expect(reachSummary(persona({}))).toBe("Main workspace");
		expect(reachSummary(persona({ reach: "workspace", folders: [{ path: "/a", writable: false }, { path: "/b", writable: true }] }))).toBe("Main workspace · 2 more");
		expect(reachSummary(persona({ cwd: "/Users/me/garden", folders: [{ path: "/a", writable: false }] }))).toBe("garden · 1 more");
		// Reach is Hotline Agent's alone: a harness keeps its own access, its folders still the ones handed to it.
		expect(reachSummary(persona({ backendId: "claude-acp", reach: "machine" }))).toBe("Main workspace");
	});

	test("is left out when the record names no workspace", () => {
		expect(reachSummary(persona({ cwd: "" }))).toBeUndefined();
	});
});

describe("how the menu sits in its pane", () => {
	test("overflows only when the live part is taller than its scrollport", () => {
		expect(paneFit({ scrollport: 735, content: 735, pinned: 125, whole: false }).overflow).toBe(false);
		expect(paneFit({ scrollport: 370, content: 503, pinned: 125, whole: false }).overflow).toBe(true);
	});

	test("scrolls whole when pinning the pages would leave under the least room, and settles there", () => {
		const least = MENU_LEAST_ROOM + MENU_FADE;
		expect(paneFit({ scrollport: least, content: 900, pinned: 125, whole: false }).whole).toBe(false);
		const short = paneFit({ scrollport: least - 1, content: 900, pinned: 125, whole: false });
		expect(short.whole).toBe(true);
		// Scrolling whole, the scrollport has the pages' height back; the sum is the same, so it stays whole.
		expect(paneFit({ scrollport: least - 1 + 125, content: 1025, pinned: 125, whole: true }).whole).toBe(true);
		// Grown past the line, it pins them again.
		expect(paneFit({ scrollport: least + 125, content: 1025, pinned: 125, whole: true }).whole).toBe(false);
	});
});

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

describe("the pane", () => {
	let act: typeof import("react").act;
	let root: Root;
	let container: HTMLDivElement;
	let teardown: () => Promise<void>;
	let restores: (() => void)[];
	let dm: TranscriptEvent[];
	let schedules: ScheduleEntry[];
	let room: unknown[];

	const persona: Persona = {
		id: "goldie-now", name: "Goldie", goal: "Garden research and slide decks", backendId: "hotline", cwd: "/data/workspaces/goldie-now",
		folders: [{ path: "/a", writable: false }],
		mcpPolicy: { mode: "none", serverIds: [] }, skillPolicy: { mode: "none", names: [] },
		backgroundWork: false, sessionCheckpoints: [], createdAt: 1, updatedAt: 1,
	};
	const session: SessionInfo = {
		personaId: "goldie-now", state: "idle", contextRestored: false, models: [], modes: [], configs: [], slashCommands: [],
		capabilities: { activeInput: false, loadSession: false, resume: false, fork: false, mcpHttp: false, image: false, additionalDirectories: false },
	};
	const row = (more: Partial<Persona> = {}): RosterEntry => ({ persona: { ...persona, ...more }, session, waiting: false, drawing: false });

	beforeEach(async () => {
		restores = [];
		dm = [];
		schedules = [];
		room = [];
		({ teardown } = installDom({ ResizeObserver: NoResize, requestAnimationFrame: () => 0, cancelAnimationFrame: () => {} }));
		replaceDesks([{ id: "local", name: "This computer", kind: "local", origin: "", token: "" }]);
		const connection = wireFor("local");
		const open = spyOn(connection, "onConnection").mockImplementation((watcher) => {
			watcher("open");
			return () => {};
		});
		restores.push(() => open.mockRestore());
		const subscription = spyOn(connection, "subscribe").mockImplementation(((target: unknown, handlers: { snapshot(items: unknown[]): void }) => {
			const asked = target as { threadId?: { kind: string }; schedules?: string } | string;
			const first = asked === "room" ? room : typeof asked === "object" && asked.schedules !== undefined ? schedules : typeof asked === "object" && asked.threadId?.kind === "dm" ? dm : [];
			queueMicrotask(() => handlers.snapshot(first));
			return () => {};
		}) as Wire["subscribe"]);
		restores.push(() => subscription.mockRestore());
		const command = spyOn(connection, "command").mockImplementation((async (cmd: string) => {
			if (cmd === "thread.list") return [];
			if (cmd === "inbox.list") return { items: [] };
			if (cmd === "backends.list") return [];
			throw new Error(`Not in this test: ${cmd}`);
		}) as Wire["command"]);
		restores.push(() => command.mockRestore());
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

	const settle = async () => {
		for (let at = 0; at < 4; at++) await act(async () => new Promise((resolve) => setTimeout(resolve, 0)));
	};

	async function draw(teammate: RosterEntry, opened: unknown[] = []) {
		const { MenuPane } = await import("../src/components/MenuPane");
		await act(async () =>
			root.render(
				<MenuPane entry={teammate} roster={[teammate]} current={null} width={300} onWidth={() => {}} overlay={false}
					onConversation={() => {}} onThread={() => {}} onOpenThread={(open) => opened.push(open)} onProcess={() => {}} onAllThreads={() => {}}
					onSearch={() => {}} onFiles={() => {}} onAgent={() => {}} onSettings={() => {}} models={[]} onSaid={() => {}} />,
			),
		);
		await settle();
		const pane = container.querySelector<HTMLElement>("#conversation-menu")!;
		return {
			pane,
			labels: [...pane.querySelectorAll(".menu-label")].map((one) => one.textContent),
			titles: [...pane.querySelectorAll(".menu-row-title")].map((one) => one.textContent),
		};
	}

	test("heads its column with the teammate: name, goal and reach, no face of its own, the name on the close key's line", async () => {
		const { pane } = await draw(row());
		const profile = pane.querySelector("nav .menu-profile")!;
		// The rail and the band's pill already show the face (owner, 2026-12-09).
		expect(profile.querySelector(".avatar, img")).toBeNull();
		// A goal that fits its two lines is plain words.
		expect(profile.querySelector(".menu-profile-goal")?.hasAttribute("role")).toBe(false);
		expect(profile.querySelector(".menu-profile-goal")?.textContent).toBe("Garden research and slide decks");
		expect(profile.querySelector(".menu-profile-reach")?.textContent).toBe("Main workspace · 1 more");
		// The name heads the pane in its band, as a page's title does, and nothing else is there.
		expect(pane.querySelector(".band .band-row > h2.menu-profile-name")?.textContent).toBe("Goldie");
		expect(pane.querySelector(".band")?.textContent).toBe("Goldie");
		expect(pane.querySelector(".band .avatar, .band img, .band button")).toBeNull();
	});

	test("a goal past its two lines is one key: a press shows it whole, another folds it", async () => {
		// The window lays nothing out: say the words are taller than their box, as a clamped goal is.
		const tall = Object.getOwnPropertyDescriptor(window.HTMLElement.prototype, "scrollHeight");
		Object.defineProperty(window.HTMLElement.prototype, "scrollHeight", { configurable: true, get: () => 60 });
		try {
			const goal = "Help me with whatever I bring you in text, on a call or as a file, and say plainly when something cannot be done";
			const { pane } = await draw(row({ goal }));
			const key = () => pane.querySelector<HTMLElement>("nav .menu-profile div.menu-profile-goal[role='button']")!;
			// The same words, never a button: WebKit does not clamp a button's lines, and the measure would never settle.
			expect(pane.querySelector("nav .menu-profile button")).toBeNull();
			expect(key().tabIndex).toBe(0);
			expect(key().textContent).toBe(goal);
			expect(key().getAttribute("aria-expanded")).toBe("false");
			expect(key().hasAttribute("data-open")).toBe(false);
			await act(async () => key().click());
			expect(key().getAttribute("aria-expanded")).toBe("true");
			expect(key().hasAttribute("data-open")).toBe(true);
			await act(async () => key().click());
			expect(key().getAttribute("aria-expanded")).toBe("false");
		} finally {
			if (tall !== undefined) Object.defineProperty(window.HTMLElement.prototype, "scrollHeight", tall);
			else Reflect.deleteProperty(window.HTMLElement.prototype, "scrollHeight");
		}
	});

	test("leaves out a goal it does not have, and NEXT and RECENT while they have nothing", async () => {
		const { pane, labels, titles } = await draw(row({ goal: "  " }));
		expect(pane.querySelector(".menu-profile-goal")).toBeNull();
		expect(labels).toEqual(["Threads"]);
		expect(titles).toEqual(["Conversation", "All threads", "Search", "Files and links", "Settings", "Agent"]);
	});

	test("lists its next run and its last files between the threads and the pinned pages, each opening where it lives", async () => {
		const tomorrow = new Date(Date.now() + 86_400_000);
		tomorrow.setHours(9, 0, 0, 0);
		// A teammate of its own: the window keeps a conversation it read a while, so an earlier test's stays read.
		schedules = [{ id: "j-brief", personaId: "goldie-files", name: "Morning brief", kind: "loop", prompt: "Brief me", every: 86_400_000, nextAt: tomorrow.getTime() }];
		room = [{ kind: "schedule", id: "j-brief", personaId: "goldie-files", prompt: "Brief me", every: 86_400_000, nextAt: tomorrow.getTime(), createdAt: 1, operatorCreated: true }];
		dm = [
			said("agent", "a1", 1, [file("notes.bin", { mimeType: "application/octet-stream", size: 12_288 })]),
			said("user", "u1", 2, [file("mine.txt")]),
			said("agent", "a2", 3, [file("The-Fig.pptx", { size: 4_823_449 })]),
		];
		const opened: unknown[] = [];
		const { pane, labels, titles } = await draw(row({ id: "goldie-files" }), opened);
		expect(labels).toEqual(["Threads", "Next", "Recent"]);
		expect(titles).toEqual(["Conversation", "All threads", "Morning brief", "The-Fig.pptx", "notes.bin", "Search", "Files and links", "Settings", "Agent"]);
		const rows = [...pane.querySelectorAll<HTMLButtonElement>("nav button.menu-row")];
		const brief = rows.find((one) => one.textContent?.startsWith("Morning brief"))!;
		expect(brief.querySelector(".menu-row-under")?.textContent).toMatch(/^Tomorrow 9am$/i);
		const notes = rows.find((one) => one.textContent?.startsWith("notes.bin"))!;
		expect(notes.querySelector(".menu-row-value")?.textContent).toBe("12 KB");
		expect(notes.getAttribute("aria-label")).toBe("notes.bin, 12 KB");
		// Keyboard reach: they are buttons in the column, before the pinned pages.
		const order = [...pane.querySelectorAll<HTMLButtonElement>("button.menu-row")].map((one) => one.querySelector(".menu-row-title")?.textContent);
		expect(order.indexOf("notes.bin")).toBeLessThan(order.indexOf("Search"));
		await act(async () => brief.click());
		await act(async () => notes.click());
		// The job opens its thread; a file with no Open of its own opens its line of the conversation, as Files and links does.
		expect(opened).toEqual([
			{ thread: { kind: "job", key: "j-brief" }, title: "Morning brief" },
			{ thread: { kind: "dm", key: "goldie-files" }, title: "Goldie", eventId: "a1" },
		]);
	});

	test("pins the pages over Agent at the foot, the boundary over them off until the live part overflows", async () => {
		const { pane } = await draw(row());
		const pages = pane.querySelector(".menu-foot > .menu-pages")!;
		expect([...pages.querySelectorAll(".menu-row-title")].map((one) => one.textContent)).toEqual(["Search", "Files and links", "Settings"]);
		expect(pages.hasAttribute("data-overflow")).toBe(false);
		expect(pane.querySelector(".menu-scroll-over")).toBeNull();
		expect(pane.querySelector(".menu-foot")?.hasAttribute("data-whole")).toBe(false);
	});
});
