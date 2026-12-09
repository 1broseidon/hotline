import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { Window } from "happy-dom";
import type { BrowserView, Persona, RosterEntry, SessionInfo, ThreadSearchHit, TranscriptEvent } from "../src/generated/contract";
import type { MenuPage } from "../src/menu";
import type { ThreadRef } from "../src/components/Transcript";
import type { Wire } from "../src/wire";
import { installDom } from "./dom";

// The desk's menu takes the phone's three rows it lacked (hotline-mobile
// conversation-menu.ts menuActions): its desk Browser for a teammate with no
// computer, Search in the conversation, and the conversation's Files and
// links, each a row that works or no row at all.

const query = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
Object.assign(globalThis, { window: { matchMedia: query } });
const { browserLine, BROWSER_LINGER_MS } = await import("../src/menu");
const { sharedIn, messageLinks } = await import("../src/sharedFiles");

const NOW = new Date(2026, 10, 30, 15, 0).getTime();

describe("the Browser row's line, as the phone says it", () => {
	const view = (more: Partial<BrowserView> = {}): BrowserView => ({ phase: "teammate", url: "https://accounts.example.com/", title: "Sign in", activeAt: NOW - 600_000, ...more });

	test("is no row while the teammate has no browser this run", () => {
		expect(browserLine(undefined, NOW)).toBeNull();
	});

	test("says Needs you in amber, with what for, while the browser waits on the person", () => {
		expect(browserLine(view({ needs: "Sign in to continue" }), NOW)).toEqual({ under: "Needs you · Sign in to continue", tone: "needs" });
		expect(browserLine(view({ needs: "" }), NOW)).toEqual({ under: "Needs you", tone: "needs" });
	});

	test("says In use while the teammate is using it or the person has it, and nothing once it has lingered", () => {
		expect(browserLine(view({ activeAt: NOW - 5_000 }), NOW)).toEqual({ under: "In use", tone: "lit" });
		expect(browserLine(view({ phase: "person" }), NOW)).toEqual({ under: "In use", tone: "lit" });
		expect(browserLine(view({ activeAt: NOW - BROWSER_LINGER_MS - 1 }), NOW)).toEqual({});
	});
});

const user = (id: string, ts: number, text: string, more: Partial<Extract<TranscriptEvent, { kind: "user" }>> = {}): TranscriptEvent => ({ kind: "user", id, ts, text, ...more });
const agent = (id: string, ts: number, text: string, more: Partial<Extract<TranscriptEvent, { kind: "agent" }>> = {}): TranscriptEvent => ({ kind: "agent", id, ts, text, ...more });

describe("the files and links in a conversation", () => {
	test("are the files sent either way and the links in the words, newest first, a link said again counted once at its newest", () => {
		const events: TranscriptEvent[] = [
			user("u1", 1_000, "Here's the lease, and see https://example.com/lease.", { attachments: [{ kind: "file", name: "lease.pdf", path: "/tmp/lease.pdf", size: 120_000 }] }),
			agent("a1", 2_000, "Read it. The [council's page](https://council.gov.uk/tax) explains the band.", { attachments: [{ kind: "file", name: "summary.md", path: "/w/summary.md" }] }),
			{ kind: "chapter", id: "c1", ts: 2_500, backendId: "hotline", title: "Lease" } as TranscriptEvent,
			agent("a2", 3_000, "Again: https://example.com/lease"),
			// A line still being sent, and a reaction, are no messages.
			user("saying:1", 4_000, "https://pending.example.com"),
			user("u2", 5_000, "> Again: https://example.com/lease\n\n👍"),
		];
		const { files, links } = sharedIn(events);
		expect(files.map((file) => [file.file.name, file.from, file.eventId, file.index])).toEqual([
			["summary.md", "them", "a1", 0],
			["lease.pdf", "me", "u1", 0],
		]);
		expect(links.map((link) => [link.text, link.host, link.eventId])).toEqual([
			["example.com", "example.com", "a2"],
			["council's page", "council.gov.uk", "a1"],
		]);
	});

	test("read links as the window's Markdown draws them: words, <…>, bare addresses; never in code, never a picture", () => {
		const text = [
			"See [**the docs**](https://docs.example.com/a_b) and <https://angle.example.com/x>.",
			"Bare: www.example.org, and (https://paren.example.com/p).",
			"Not `https://code.example.com` nor ![shot](https://img.example.com/a.png).",
			"```",
			"https://fenced.example.com",
			"```",
			"Not a web link: [mail](mailto:a@b.c).",
		].join("\n");
		expect(messageLinks(text)).toEqual([
			{ text: "the docs", url: "https://docs.example.com/a_b" },
			{ text: "https://angle.example.com/x", url: "https://angle.example.com/x" },
			{ text: "http://www.example.org", url: "http://www.example.org" },
			{ text: "https://paren.example.com/p", url: "https://paren.example.com/p" },
		]);
	});
});

const persona = (id: string, name: string, more: Partial<Persona> = {}): Persona => ({
	id, name, goal: "", backendId: "hotline", cwd: `/work/${id}`,
	mcpPolicy: { mode: "none", serverIds: [] }, skillPolicy: { mode: "none", names: [] },
	backgroundWork: false, sessionCheckpoints: [], createdAt: 1, updatedAt: 1, ...more,
});
const session = (personaId: string, browser?: BrowserView): SessionInfo => ({
	personaId, state: "idle", contextRestored: false, models: [], modes: [], configs: [], slashCommands: [],
	capabilities: { activeInput: false, loadSession: false, resume: false, fork: false, mcpHttp: false, image: false, additionalDirectories: false },
	...(browser !== undefined ? { browser } : {}),
});

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

describe("the rows and their pages", () => {
	let act: typeof import("react").act;
	let root: Root;
	let container: HTMLDivElement;
	let dom: Window;
	let teardown: () => Promise<void>;
	let restores: (() => void)[];
	/** What the desk was asked, and what the shell was. */
	let calls: { cmd: string; params: Record<string, unknown> }[];
	let shell: { cmd: string; params: Record<string, unknown> }[];
	let tape: TranscriptEvent[];
	let hits: ThreadSearchHit[];

	beforeEach(async () => {
		restores = [];
		calls = [];
		shell = [];
		tape = [];
		hits = [];
		({ dom, teardown } = installDom({ ResizeObserver: NoResize, requestAnimationFrame: (run: (at: number) => void) => {
			// At once: a frame after teardown would find no document.
			run(0);
			return 0;
		}, cancelAnimationFrame: () => {} }));
		// The window runs in the shell, on this computer's desk.
		Object.assign(dom, {
			__hotlineDesk: { platform: "macos", origin: "", token: "" },
			__TAURI_INTERNALS__: {
				invoke: async (cmd: string, params: Record<string, unknown>) => {
					shell.push({ cmd, params });
					return null;
				},
			},
		});
		const { replaceDesks, wireFor } = await import("../src/desks");
		replaceDesks([{ id: "local", name: "This computer", kind: "local", origin: "", token: "" }]);
		const connection = wireFor("local");
		const open = spyOn(connection, "onConnection").mockImplementation((watcher) => {
			watcher("open");
			return () => {};
		});
		restores.push(() => open.mockRestore());
		const subscription = spyOn(connection, "subscribe").mockImplementation(((target: { threadId?: { kind: string } }, handlers: { snapshot(items: unknown[]): void }) => {
			const first = target.threadId?.kind === "dm" ? tape : [];
			queueMicrotask(() => handlers.snapshot(first));
			return () => {};
		}) as Wire["subscribe"]);
		restores.push(() => subscription.mockRestore());
		const command = spyOn(connection, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
			calls.push({ cmd, params });
			if (cmd === "thread.list") return [];
			if (cmd === "inbox.list") return { items: [] };
			if (cmd === "backends.list") return [];
			if (cmd === "chapter.list") return [];
			if (cmd === "search.thread") return { hits, truncated: false };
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
		(await import("../src/desks")).replaceDesks([]);
		for (const restore of restores.reverse()) restore();
		await teardown();
	});

	const settle = async (ms = 0) => {
		for (let at = 0; at < 4; at++) await act(async () => new Promise((resolve) => setTimeout(resolve, ms)));
	};

	async function menu(entry: RosterEntry, picked: string[] = []) {
		const { MenuPane } = await import("../src/components/MenuPane");
		await act(async () =>
			root.render(
				<MenuPane entry={entry} roster={[entry]} current={null} width={300} onWidth={() => {}} overlay={false}
					onConversation={() => {}} onThread={() => {}} onOpenThread={() => {}} onProcess={() => {}} onAllThreads={() => {}}
					onSearch={() => picked.push("search")} onFiles={() => picked.push("files")} onAgent={() => {}} onSettings={() => {}} models={[]} onSaid={() => {}} />,
			),
		);
		await settle();
		const rows = [...container.querySelectorAll<HTMLButtonElement>(".menu-rows button.menu-row")];
		return { rows, titles: rows.map((row) => row.querySelector(".menu-row-title")?.textContent) };
	}

	const quill = (more: Partial<Persona> = {}, browser?: BrowserView, id = "quill"): RosterEntry => ({ persona: persona(id, "Quill", more), session: session(id, browser), waiting: false, drawing: false });
	const waiting: BrowserView = { phase: "teammate", url: "https://accounts.example.com/", title: "Sign in", activeAt: Date.now() - 600_000, needs: "Sign in to continue" };

	test("a teammate with its desk browser and no computer has a Browser row, which says Needs you in amber and opens the browser", async () => {
		const picked: string[] = [];
		const { rows, titles } = await menu(quill({}, waiting), picked);
		// The Model row is not in the list: it stands pinned at the foot, above the plan.
		expect(titles).toEqual(["Browser", "Search", "Files and links", "Settings"]);
		const browser = rows[0]!;
		expect(browser.querySelector(".menu-row-under")?.textContent).toBe("Needs you · Sign in to continue");
		expect(browser.querySelector(".menu-row-under")?.getAttribute("data-tone")).toBe("needs");
		await act(async () => browser.click());
		await settle();
		expect(shell).toContainEqual({ cmd: "browser_pane_open", params: { personaId: "quill", name: "Quill" } });
		// Search and Files and links open their pages.
		await act(async () => rows[1]!.click());
		await act(async () => rows[2]!.click());
		expect(picked).toEqual(["search", "files"]);
	});

	test("a quiet browser's row has no line; no browser, or a computer, is no Browser row", async () => {
		const { needs: _gone, ...quietView } = waiting;
		const quiet = await menu(quill({}, quietView));
		expect(quiet.titles[0]).toBe("Browser");
		expect(quiet.rows[0]?.querySelector(".menu-row-under")).toBeNull();
		expect((await menu(quill())).titles).toEqual(["Search", "Files and links", "Settings"]);
		// With a computer the computer is the row, as on the phone: never a Browser row beside it.
		const computing = await menu(quill({ computer: { enabled: true } } as Partial<Persona>, waiting));
		expect(computing.titles).not.toContain("Browser");
	});

	/** A page of the menu; `id` a teammate whose conversation this window has not read yet. */
	async function page(at: MenuPage, out: { pages: MenuPage[]; opened: ThreadRef[]; backs: number[]; said: (string | null)[] }, id = "quill") {
		const { MenuPageView } = await import("../src/components/MenuPages");
		const entry = quill({}, undefined, id);
		await act(async () =>
			root.render(
				<MenuPageView page={at} entry={entry} roster={[entry]} jobs={[]} models={[]} onPage={(next) => out.pages.push(next)} onBack={() => out.backs.push(1)} onSaid={(said) => out.said.push(said)} onProviders={() => {}}
					onOpenThread={(open) => out.opened.push(open)} onOpenTeammateThread={() => {}} onFollowUp={() => {}} onGoToCard={() => {}} onAskLoop={() => {}} onDeleted={() => {}} />,
			),
		);
		await settle(10);
	}
	const fresh = () => ({ pages: [] as MenuPage[], opened: [] as ThreadRef[], backs: [] as number[], said: [] as (string | null)[] });

	test("the Search page asks this teammate's conversation only, focused as it opens, and a pick shows the line in the conversation", async () => {
		hits = [
			{ kind: "message", eventId: "e-2", ts: NOW - 60_000, from: "them", excerpt: "The boiler service is booked for Tuesday" },
			{ kind: "message", eventId: "e-1", ts: NOW - 120_000, from: "me", excerpt: "Can you book the boiler?" },
		];
		const out = fresh();
		await page({ kind: "search", query: "boiler" }, out);
		await settle(200);
		expect(container.querySelector(".band .menu-back")?.textContent).toBe("Search");
		const field = container.querySelector<HTMLInputElement>('input[type="search"]')!;
		expect(document.activeElement).toBe(field);
		expect(field.placeholder).toBe("Search Quill");
		// The thread's own search, for this teammate; never the team's.
		expect(calls.filter((call) => call.cmd === "search.thread").map((call) => call.params)).toContainEqual({ personaId: "quill", query: "boiler" });
		expect(calls.some((call) => call.cmd === "search.all")).toBe(false);
		const lines = [...container.querySelectorAll<HTMLButtonElement>("button.hit")];
		expect(lines.map((line) => line.querySelector("span")?.textContent)).toEqual(["The boiler service is booked for Tuesday", "You: Can you book the boiler?"]);
		await act(async () => lines[1]!.click());
		expect(out.opened).toEqual([{ thread: { kind: "dm", key: "quill" }, title: "Quill", eventId: "e-1" }]);
		// Typing goes on the page; Escape clears it, then steps back.
		await act(async () => field.dispatchEvent(new dom.KeyboardEvent("keydown", { key: "Escape", bubbles: true }) as unknown as Event));
		expect(out.pages).toEqual([{ kind: "search" }]);
		expect(out.backs).toEqual([]);
		await page({ kind: "search" }, out);
		const empty = container.querySelector<HTMLInputElement>('input[type="search"]')!;
		await act(async () => empty.dispatchEvent(new dom.KeyboardEvent("keydown", { key: "Escape", bubbles: true }) as unknown as Event));
		expect(out.backs).toEqual([1]);
	});

	test("the Files and links page lists what the tape holds, newest first; a file opens as its message opens it, a link as a message's does", async () => {
		tape = [
			user("u1", NOW - 3_000_000, "The lease: https://example.com/lease", { attachments: [{ kind: "file", name: "lease.pdf", path: "/home/me/lease.pdf", size: 2048 }] }),
			agent("a1", NOW - 2_000_000, "Packed the photos.", { attachments: [{ kind: "file", name: "photos.zip", path: "/w/photos.zip", mimeType: "application/zip" }] }),
			agent("a2", NOW - 1_000_000, "The report.", { attachments: [{ kind: "file", name: "report.pdf", path: "/w/report.pdf", mimeType: "application/pdf" }] }),
		];
		const out = fresh();
		await page({ kind: "files" }, out, "quill-files");
		expect(container.querySelector(".band .menu-back")?.textContent).toBe("Files and links");
		const tabs = [...container.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
		expect(tabs.map((tab) => tab.textContent)).toEqual(["Files 3", "Links 1"]);
		expect(tabs[0]?.getAttribute("aria-selected")).toBe("true");
		const rows = () => [...container.querySelectorAll<HTMLButtonElement>(".spine-body button.list-row")];
		expect(rows().map((row) => row.querySelector(".list-title-text")?.textContent)).toEqual(["report.pdf", "photos.zip", "lease.pdf"]);
		expect(rows().map((row) => row.querySelector(".list-line")?.textContent)).toEqual(["Quill", "Quill", "You · 2 KB"]);
		// A PDF the teammate sent opens in its own app, as its message's Open does.
		await act(async () => rows()[0]!.click());
		await settle();
		expect(shell).toContainEqual({ cmd: "open_sent_file", params: { path: "/w/report.pdf" } });
		// One its message has no Open for shows that message.
		expect(rows()[1]?.title).toBe("Show message");
		await act(async () => rows()[1]!.click());
		expect(out.opened).toEqual([{ thread: { kind: "dm", key: "quill-files" }, title: "Quill", eventId: "a1" }]);
		// Links.
		await act(async () => tabs[1]!.click());
		expect(out.pages).toEqual([{ kind: "files", tab: "links" }]);
		await page({ kind: "files", tab: "links" }, out, "quill-files");
		expect(rows().map((row) => [row.querySelector(".list-title-text")?.textContent, row.querySelector(".list-line")?.textContent])).toEqual([["example.com", "example.com"]]);
		await act(async () => rows()[0]!.click());
		await settle();
		expect(shell.some((call) => JSON.stringify(call.params).includes("https://example.com/lease"))).toBe(true);
	});

	test("an empty conversation says so in one quiet line", async () => {
		const out = fresh();
		await page({ kind: "files" }, out);
		expect(container.querySelector(".spine-empty")?.textContent).toBe("No files yet");
		await page({ kind: "files", tab: "links" }, out);
		expect(container.querySelector(".spine-empty")?.textContent).toBe("No links yet");
	});
});
