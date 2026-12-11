import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import { useState } from "react";
import type { Persona, RosterEntry, ScheduledJob, SessionInfo, SessionProcess, ThreadSummary } from "../src/generated/contract";
import type { MenuPage } from "../src/menu";
import type { Wire } from "../src/wire";
import { installDom } from "./dom";

// The desk window takes on the phone's conversation menu (owner's answers,
// 2026-11-29, direction A): one right-hand pane, opened by a count key in the
// band that carries how many threads run and an amber mark when one waits on
// the person. It lists only the threads going now, as a quiet tree, then its
// rows, and the plan at its foot.

const query = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
Object.assign(globalThis, { window: { matchMedia: query } });
const { menuThreads, loadMenuOpen, saveMenuOpen, MENU_THREADS } = await import("../src/menu");
const { listItems } = await import("../src/threadList");
const { replaceDesks, wireFor } = await import("../src/desks");

const NOW = new Date(2026, 10, 29, 15, 0).getTime();
const persona = (id: string, name: string): Persona => ({
	id, name, goal: "", backendId: "hotline", cwd: `/work/${id}`,
	mcpPolicy: { mode: "none", serverIds: [] }, skillPolicy: { mode: "none", names: [] },
	backgroundWork: false, sessionCheckpoints: [], createdAt: 1, updatedAt: 1,
});
const session = (personaId: string, processes: SessionProcess[] = []): SessionInfo => ({
	personaId, state: "idle", contextRestored: false, models: [], modes: [], configs: [], slashCommands: [],
	capabilities: { activeInput: false, loadSession: false, resume: false, fork: false, mcpHttp: false, image: false, additionalDirectories: false },
	...(processes.length > 0 ? { processes } : {}),
});
const listed = (kind: ThreadSummary["thread"]["kind"], key: string, more: Partial<ThreadSummary> = {}): ThreadSummary => ({
	thread: { kind, key }, personaId: "goldie", state: "live", startedAt: new Date(2026, 10, 29, 14, 41).getTime(), updatedAt: NOW - 60_000, working: false, waiting: false, ...more,
});
const items = (rows: ThreadSummary[]) => listItems({ rows, runs: [], jobs: [], asides: [], listedFor: "goldie", nameOf: () => undefined, personName: "", now: NOW });
const tree = (rows: ThreadSummary[], current: string | null = null, processes: SessionProcess[] = []) => menuThreads({ items: items(rows), rows, processes, current, now: NOW });

const reminders = listed("side", "s-remind", { title: "Draft the renewal reminders", working: true });
const dentist = listed("side", "s-dentist", { title: "Reschedule the dentist", waiting: true, startedAt: new Date(2026, 10, 29, 14, 38).getTime() });
const boiler = listed("run", "r-boiler", { title: "Compare three boiler services", working: true });
const parked = listed("side", "s-parked", { title: "Pick a new bank", state: "parked", updatedAt: NOW - 3 * 86_400_000 });
const ended = listed("side", "s-ended", { title: "Book the flight", state: "closed", end: "agent", outcome: "Booked." });

describe("the menu's tree", () => {
	test("lists only what is going now: working, waiting on the person in amber, never parked or ended", () => {
		const { rows } = tree([reminders, dentist, boiler, parked, ended]);
		expect(rows.map((row) => row.key)).toEqual(["side:s-remind", "side:s-dentist", "run:r-boiler"]);
		const byKey = Object.fromEntries(rows.map((row) => [row.key, row]));
		expect(byKey["side:s-remind"]).toMatchObject({ live: true, needs: false });
		expect(byKey["side:s-remind"]?.under).toMatch(/^Working · 2:41\sPM$/);
		expect(byKey["side:s-dentist"]).toMatchObject({ live: false, needs: true });
		expect(byKey["side:s-dentist"]?.under).toMatch(/^Needs you · 2:38\sPM$/);
		expect(byKey["run:r-boiler"]).toMatchObject({ under: "Helper · Working", live: true });
		// Each opens as the Threads list's row does.
		expect(byKey["run:r-boiler"]?.open).toEqual({ thread: { kind: "run", key: "r-boiler" }, title: "Compare three boiler services" });
	});

	test("always lists the thread on screen, whatever its standing, so the menu says where the person is", () => {
		expect(tree([reminders, parked], "side:s-parked").rows.map((row) => row.key)).toEqual(["side:s-remind", "side:s-parked"]);
		expect(tree([reminders, parked], "side:s-parked").rows[1]?.under).toMatch(/^Open · /);
	});

	test("stops at five and says there is more, which All threads lists; the one on screen stays past the cap", () => {
		const many = Array.from({ length: 7 }, (_, at) => listed("side", `s-${at}`, { title: `Thread ${at}`, working: true, updatedAt: NOW - at * 1_000 }));
		const capped = tree(many);
		expect(capped.rows).toHaveLength(MENU_THREADS);
		expect(capped.more).toBe(true);
		expect(tree(many, "side:s-6").rows.map((row) => row.key)).toContain("side:s-6");
		expect(tree([reminders]).more).toBe(false);
		expect(tree([reminders, parked]).more).toBe(true);
	});

	test("lists the commands left running after the threads, each opening its card", () => {
		const server: SessionProcess = { id: "p1", title: "cd site && npm run dev", startedAt: NOW - 60_000, state: "running" };
		const { rows } = tree([reminders], null, [server]);
		expect(rows.map((row) => row.key)).toEqual(["side:s-remind", "process:p1"]);
		expect(rows[1]).toMatchObject({ title: "npm run dev", under: "Command · Running", live: true, processId: "p1" });
	});

	test("counts what runs for the key, not what waits, and says when something waits on the person", () => {
		expect(tree([reminders, dentist, boiler, parked])).toMatchObject({ running: 2, waiting: true });
		expect(tree([parked, ended])).toMatchObject({ running: 0, waiting: false });
	});

	test("counts the commands left running as the tree shows them, so the key's number is the menu's live rows (owner, 2026-11-30)", () => {
		const server: SessionProcess = { id: "p1", title: "npm run dev", startedAt: NOW - 60_000, state: "running" };
		const live = (menu: ReturnType<typeof tree>) => menu.rows.filter((row) => row.live).length;
		// One command and no thread: 1.
		const alone = tree([parked], null, [server]);
		expect(alone.running).toBe(1);
		expect(alone.running).toBe(live(alone));
		// One thread and one command: 2.
		const both = tree([reminders, parked], null, [server]);
		expect(both.running).toBe(2);
		expect(both.running).toBe(live(both));
		// A command stopping counts only as its row says it is live.
		const stopping: SessionProcess = { ...server, id: "p2", state: "stopping" };
		const winding = tree([reminders], null, [server, stopping]);
		const row = winding.rows.find((one) => one.processId === "p2");
		expect(row).toBeDefined();
		expect(winding.running).toBe(1 + 1 + (row?.live ? 1 : 0));
		expect(winding.running).toBe(live(winding));
	});
});

describe("whether the menu stays open", () => {
	test("is remembered by the window, and closed when nothing was kept", () => {
		const kept = new Map<string, string>();
		const storage = { getItem: (key: string) => kept.get(key) ?? null, setItem: (key: string, value: string) => void kept.set(key, value) };
		expect(loadMenuOpen(storage)).toBe(false);
		saveMenuOpen(true, storage);
		expect(loadMenuOpen(storage)).toBe(true);
		saveMenuOpen(false, storage);
		expect(loadMenuOpen(storage)).toBe(false);
	});
});

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

describe("the key and the pane", () => {
	let act: typeof import("react").act;
	let root: Root;
	let container: HTMLDivElement;
	let teardown: () => Promise<void>;
	let restores: (() => void)[];
	let threads: ThreadSummary[];
	let sentCommands: string[];
	const goldie = persona("goldie-menu", "Goldie");
	const entry = (processes: SessionProcess[] = []): RosterEntry => ({
		persona: { ...goldie, backendId: "gemini", modelId: "gemini-9" }, session: session("goldie-menu", processes), waiting: false, drawing: false,
		sides: [{ sideId: "s-remind", title: "Draft the renewal reminders", startedAt: 1, working: true }],
		subagents: [{ runId: "r-boiler", title: "Compare three boiler services", startedAt: 1 }],
	});

	beforeEach(async () => {
		restores = [];
		threads = [reminders, dentist, boiler, parked];
		({ teardown } = installDom({ ResizeObserver: NoResize, requestAnimationFrame: () => 0, cancelAnimationFrame: () => {} }));
		replaceDesks([{ id: "local", name: "This computer", kind: "local", origin: "", token: "" }]);
		const connection = wireFor("local");
		const open = spyOn(connection, "onConnection").mockImplementation((watcher) => {
			watcher("open");
			return () => {};
		});
		restores.push(() => open.mockRestore());
		const subscription = spyOn(connection, "subscribe").mockImplementation(((target: { threadId?: { kind: string } }, handlers: { snapshot(items: unknown[]): void }) => {
			const first = target.threadId?.kind === "dm" ? [{ kind: "chapter", id: "c1", ts: 1, backendId: "hotline", title: "Renewals and the boiler" }] : [];
			queueMicrotask(() => handlers.snapshot(first));
			return () => {};
		}) as Wire["subscribe"]);
		restores.push(() => subscription.mockRestore());
		sentCommands = [];
		const command = spyOn(connection, "command").mockImplementation((async (cmd: string) => {
			sentCommands.push(cmd);
			if (cmd === "thread.list") return threads;
			if (cmd === "inbox.list") return { items: [] };
			if (cmd === "backends.list") return [];
			if (cmd === "chapter.start_fresh") return null;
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

	test("the key carries the running count and an amber mark, and says both to a screen reader", async () => {
		const { MenuKey } = await import("../src/components/MenuPane");
		const toggles: number[] = [];
		const row = entry();
		await act(async () => root.render(<MenuKey entry={row} roster={[row]} current={null} open={false} onToggle={() => toggles.push(1)} />));
		await settle();
		const key = container.querySelector<HTMLButtonElement>("button.menu-key")!;
		expect(key.querySelector(".menu-key-count")?.textContent).toBe("2");
		expect(key.querySelector(".menu-key-mark")).not.toBeNull();
		expect(key.getAttribute("aria-label")).toBe("Menu, 2 threads running, a thread needs you");
		expect(key.getAttribute("aria-expanded")).toBe("false");
		expect(key.title).toBe("Show menu");
		await act(async () => key.click());
		expect(toggles).toEqual([1]);
		// Nothing running and nothing waiting: the mark alone, no count.
		threads = [parked];
		const quiet = { ...row, sides: [], subagents: [] };
		await act(async () => root.render(<MenuKey entry={quiet} roster={[quiet]} current={null} open onToggle={() => {}} />));
		await settle();
		expect(container.querySelector(".menu-key-count")).toBeNull();
		expect(container.querySelector(".menu-key-mark")).toBeNull();
		expect(container.querySelector("button.menu-key")?.getAttribute("aria-label")).toBe("Menu");
	});

	test("the key counts a command left running, alone and beside a thread, as the menu's tree lists it", async () => {
		const { MenuKey } = await import("../src/components/MenuPane");
		const server: SessionProcess = { id: "p1", title: "npm run dev", startedAt: 1, state: "running" };
		// A command and no thread running: 1.
		threads = [parked];
		const alone = { ...entry([server]), sides: [], subagents: [] };
		await act(async () => root.render(<MenuKey entry={alone} roster={[alone]} current={null} open={false} onToggle={() => {}} />));
		await settle();
		const key = () => container.querySelector<HTMLButtonElement>("button.menu-key")!;
		expect(key().querySelector(".menu-key-count")?.textContent).toBe("1");
		expect(key().getAttribute("aria-label")).toBe("Menu, 1 thread running");
		// A thread and a command running: 2.
		threads = [reminders, parked];
		const both = { ...entry([server]), subagents: [] };
		await act(async () => root.render(<MenuKey entry={both} roster={[both]} current={null} open={false} onToggle={() => {}} />));
		await settle();
		expect(key().querySelector(".menu-key-count")?.textContent).toBe("2");
		expect(key().getAttribute("aria-label")).toBe("Menu, 2 threads running");
	});

	test("closing the menu puts focus back on what had it before it opened, as the old pane did", async () => {
		const { MenuKey, MenuPane } = await import("../src/components/MenuPane");
		const row = entry();
		const window = (open: boolean) => (
			<>
				<MenuKey entry={row} roster={[row]} current={null} open={open} onToggle={() => {}} />
				{open && (
					<MenuPane
						entry={row}
						roster={[row]}
						current={null}
						width={300}
						onWidth={() => {}}
						overlay={false}
						onConversation={() => {}}
						onThread={() => {}}
						onOpenThread={() => {}}
						onProcess={() => {}}
						onAllThreads={() => {}}
						onSearch={() => {}}
						onFiles={() => {}}
						onAgent={() => {}}
						onSettings={() => {}}
						models={[]}
						onSaid={() => {}}
					/>
				)}
			</>
		);
		await act(async () => root.render(window(false)));
		const key = container.querySelector<HTMLButtonElement>("button.menu-key")!;
		key.focus();
		await act(async () => root.render(window(true)));
		await settle();
		container.querySelector<HTMLElement>(".menu-pane button")!.focus();
		expect(document.activeElement).not.toBe(key);
		await act(async () => root.render(window(false)));
		expect(document.activeElement).toBe(container.querySelector("button.menu-key"));
	});

	test("the pane is the teammate, the conversation and the threads going now as a tree, then its rows", async () => {
		const { MenuPane } = await import("../src/components/MenuPane");
		const picked: string[] = [];
		const server: SessionProcess = { id: "p1", title: "npm run dev", startedAt: 1, state: "running" };
		const row = entry([server]);
		await act(async () =>
			root.render(
				<MenuPane
					entry={row}
					roster={[row]}
					current={null}
					width={300}
					onWidth={() => {}}
					overlay={false}
					onConversation={() => picked.push("conversation")}
					onThread={(thread) => picked.push(thread.key)}
					onOpenThread={() => {}}
					onProcess={(id) => picked.push(`process ${id}`)}
					onAllThreads={() => picked.push("all")}
					onSearch={() => picked.push("search")}
					onFiles={() => picked.push("files")}
					onAgent={() => picked.push("agent")}
					onSettings={() => picked.push("settings")}
					models={[]}
					onSaid={() => {}}
				/>,
			),
		);
		await settle();
		const pane = container.querySelector<HTMLElement>("#conversation-menu")!;
		expect(pane.getAttribute("aria-label")).toBe("Goldie's menu");
		// The band carries the teammate's name and no face: the rail and the band's pill show that (owner, 2026-12-09).
		expect(pane.querySelector(".band")?.textContent).toBe("Goldie");
		expect(pane.querySelector(".band .avatar")).toBeNull();
		expect(pane.querySelector("nav")?.getAttribute("aria-label")).toBe("Goldie's menu");
		const rows = [...pane.querySelectorAll<HTMLButtonElement>("button.menu-row")];
		const titles = rows.map((one) => one.querySelector(".menu-row-title")?.textContent);
		expect(titles).toEqual(["Conversation", "Draft the renewal reminders", "Reschedule the dentist", "Compare three boiler services", "npm run dev", "All threads", "Search", "Files and links", "Settings", "Agent"]);
		// Agent stands at the foot under the pinned pages, the plan's meters under it, and opens a page as its chevron says.
		const agent = container.querySelector<HTMLElement>(".menu-foot > .menu-row")!;
		expect(agent.querySelector(".menu-row-title")?.textContent).toBe("Agent");
		expect(agent.querySelector(".model-page-chevron")).not.toBeNull();
		// The conversation says its chapter and is where the person is; a thread has no icon, its tree line and dot say what it is.
		expect(rows[0]?.querySelector(".menu-row-under")?.textContent).toBe("Renewals and the boiler");
		expect(rows[0]?.getAttribute("aria-current")).toBe("page");
		expect(rows[1]?.hasAttribute("data-kid")).toBe(true);
		expect(rows[1]?.querySelector(".menu-row-icon")).toBeNull();
		expect(rows[1]?.querySelector(".menu-row-live")).not.toBeNull();
		expect(rows[2]?.querySelector(".menu-row-under")?.getAttribute("data-tone")).toBe("needs");
		for (const one of rows) await act(async () => one.click());
		expect(picked).toEqual(["conversation", "side:s-remind", "side:s-dentist", "run:r-boiler", "process p1", "all", "search", "files", "settings", "agent"]);
		// What runs the teammate is said once, on the Model row.
		// The agent, by its id until the desk's list names it, and its model.
		expect(rows[9]?.querySelector(".menu-row-under")?.textContent).toBe("gemini · gemini-9");
	});

	test("All threads counts what the teammate was told that the person has not read", async () => {
		const { MenuPane } = await import("../src/components/MenuPane");
		const row = { ...entry(), asidesNew: 3 };
		await act(async () =>
			root.render(
				<MenuPane entry={row} roster={[row]} current={null} width={300} onWidth={() => {}} overlay={false}
					onConversation={() => {}} onThread={() => {}} onOpenThread={() => {}} onProcess={() => {}} onAllThreads={() => {}} onSearch={() => {}} onFiles={() => {}} onAgent={() => {}} onSettings={() => {}} models={[]} onSaid={() => {}} />,
			),
		);
		await settle();
		const all = [...container.querySelectorAll<HTMLButtonElement>("button.menu-row")].find((one) => one.textContent?.startsWith("All threads"))!;
		expect(all.querySelector(".menu-row-under")?.textContent).toBe("3 new");
		expect(all.querySelector(".menu-row-under")?.getAttribute("data-tone")).toBe("lit");
	});

	test("lying over a narrow window's conversation or beside it, the pane draws no key of its own: the one key stands over its corner", async () => {
		const { MenuPane } = await import("../src/components/MenuPane");
		const row = entry();
		const draw = (overlay: boolean) =>
			act(async () =>
				root.render(
					<MenuPane entry={row} roster={[row]} current={null} width={300} onWidth={() => {}} overlay={overlay}
						onConversation={() => {}} onThread={() => {}} onOpenThread={() => {}} onProcess={() => {}} onAllThreads={() => {}} onSearch={() => {}} onFiles={() => {}} onAgent={() => {}} onSettings={() => {}} models={[]} onSaid={() => {}} />,
				),
			);
		await draw(true);
		expect(container.querySelector(".menu-slot")?.hasAttribute("data-overlay")).toBe(true);
		expect(container.querySelector("#conversation-menu .menu-key")).toBeNull();
		expect(container.querySelector(".dock-edge")).toBeNull();
		await draw(false);
		expect(container.querySelector("#conversation-menu .menu-key")).toBeNull();
		expect(container.querySelector(".dock-edge")).not.toBeNull();
	});

	test("a thread in the conversation's place has a crumb whose teammate goes back to the conversation, and its verbs stand under the menu's tree while the menu is open", async () => {
		const { ThreadPage } = await import("../src/components/ThreadPage");
		const { ThreadPlace } = await import("../src/components/thread/Pane");
		threads = [{ ...reminders, working: false }];
		const row = entry();
		const slot = document.createElement("div");
		document.body.append(slot);
		const backs: number[] = [];
		const draw = (verbs: HTMLElement | null) =>
			act(async () =>
				root.render(
					<ThreadPlace.Provider value={{ verbs }}>
						<ThreadPage open={{ thread: { kind: "side", key: "s-remind" }, title: "Draft the renewal reminders" }} entry={row} roster={[row]} onOpen={() => {}} onBack={() => backs.push(1)} onOpenInboxItem={() => {}} />
					</ThreadPlace.Provider>,
				),
			);
		await draw(slot);
		await settle();
		// No round key at the left: the pill is a crumb, the teammate the way back, then the thread and where it stands.
		expect(container.querySelector(".band .band-zone-left button")).toBeNull();
		const back = container.querySelector<HTMLButtonElement>(".band .name-crumb button.name-crumb-back")!;
		expect(back.getAttribute("aria-label")).toBe("Back to conversation");
		expect(back.title).toBe("Back to conversation");
		expect(back.querySelector(".avatar")).not.toBeNull();
		expect(back.querySelector(".name-crumb-name")?.textContent).toBe("Goldie");
		expect(container.querySelectorAll(".band .name-crumb button")).toHaveLength(1);
		expect(container.querySelector(".band .name-crumb-title")?.textContent).toBe("Draft the renewal reminders");
		expect(container.querySelector(".band .name-crumb-standing")?.textContent).toBe("Open");
		// It is the band's first key, where the round one stood, and a key the keyboard reaches.
		expect(container.querySelector(".band button")).toBe(back);
		expect(back.tabIndex).toBe(0);
		expect(slot.querySelector('button[title="End this thread"]')?.hasAttribute("data-danger")).toBe(true);
		expect(container.querySelector('.band button[title="End this thread"]')).toBeNull();
		// The menu closed, they stay reachable in the band.
		await draw(null);
		expect(container.querySelector('.band button[title="End this thread"]')).not.toBeNull();
		await act(async () => back.isConnected && back.click());
		await act(async () => container.querySelector<HTMLButtonElement>(".band .name-crumb-back")!.click());
		expect(backs.length).toBeGreaterThan(0);
		slot.remove();
	});

	/** Settings as the window holds it: the page in its state, Back as `pageBack` says, every page asked for kept. */
	async function openSettings(row: RosterEntry, jobs: ScheduledJob[] = []) {
		const { MenuPageView } = await import("../src/components/MenuPages");
		const { pageBack } = await import("../src/menu");
		const asked: MenuPage[] = [];
		function Pane() {
			const [page, setPage] = useState<MenuPage | null>({ kind: "settings" });
			if (page === null) return <p className="menu-root">Menu</p>;
			return (
				<MenuPageView page={page} entry={row} roster={[row]} jobs={jobs} models={[]} onBack={() => setPage(pageBack(page))} onSaid={() => {}} onProviders={() => {}}
					onPage={(next) => {
						asked.push(next);
						if (next.kind === "settings") setPage(next);
					}}
					onOpenThread={() => {}} onOpenTeammateThread={() => {}} onFollowUp={() => {}} onGoToCard={() => {}} onAskLoop={() => {}} onDeleted={() => {}} />
			);
		}
		await act(async () => root.render(<Pane />));
		await settle();
		return asked;
	}
	const pageName = () => container.querySelector(".menu-page")?.getAttribute("aria-label");
	const sectionRow = (title: string) => [...container.querySelectorAll<HTMLButtonElement>(".menu-page button.menu-row")].find((one) => one.querySelector(".menu-row-title")?.textContent === title)!;
	const pressBack = async () => {
		await act(async () => container.querySelector<HTMLButtonElement>(".band .menu-back")!.click());
		await settle();
	};

	test("the Settings page holds the teammate's Inbox and New chapter, as the band's teammate menu did", async () => {
		const asked = await openSettings(entry());
		expect(pageName()).toBe("Goldie's settings");
		expect(container.querySelector(".menu-page")?.classList.contains("settings-page")).toBe(true);
		expect(container.querySelector(".band .menu-back")?.textContent).toBe("Settings");
		// The inbox is a row that opens its page, as the menu's rows do, and coming back from it is Settings.
		await act(async () => sectionRow("Inbox").click());
		expect(asked).toEqual([{ kind: "inbox", from: { kind: "settings" } }]);
		// The verbs close the page, as the menu has a thread's.
		const verb = (words: string) => [...container.querySelectorAll<HTMLButtonElement>(".menu-verbs > button")].find((one) => one.textContent === words)!;
		await act(async () => verb("New chapter").click());
		expect(sentCommands).toContain("chapter.start_fresh");
		expect(verb("Remove teammate…").hasAttribute("data-danger")).toBe(true);
		expect(verb("Pin to top")).toBeDefined();
	});

	test("Settings' first page opens on the teammate's face, name, colours and goal, and keeps its permissions on the page", async () => {
		await openSettings(entry());
		const head = container.querySelector(".settings-head")!;
		expect(head.querySelector(".avatar")).not.toBeNull();
		expect(head.querySelector<HTMLInputElement>('input[aria-label="Name"]')?.value).toBe("Goldie");
		expect(head.querySelector('fieldset.swatches[aria-label="Bubble"]')).not.toBeNull();
		expect(container.querySelector('textarea[aria-label="Goal"]')).not.toBeNull();
		expect(container.querySelector(".profile-card, .grouped .profile")).toBeNull();
		const permissions = [...container.querySelectorAll("section")].find((one) => one.querySelector("h3")?.textContent === "Permissions")!;
		// The agent's own mode is on the Agent page now, not here.
		expect(permissions.textContent).not.toContain("Managed by");
		expect(permissions.textContent).toContain("Background work");
		expect(permissions.textContent).toContain("Collaboration · None");
		// The rows with a list behind them open pages, in the menu's order, each with its chevron.
		const rows = [...container.querySelectorAll(".menu-page button.menu-row")];
		expect(rows.map((one) => one.querySelector(".menu-row-title")?.textContent)).toEqual(["Folders", "Computer", "Secrets", "Tools", "Schedules", "Inbox"]);
		for (const one of rows) expect(one.querySelector(".model-page-chevron")).not.toBeNull();
	});

	test("each row opens its page in the menu's place with its title, and Back comes to Settings' first page with the focus on that row", async () => {
		await openSettings(entry());
		for (const [title, named] of [["Folders", "folders"], ["Computer", "computer"], ["Secrets", "secrets"], ["Tools", "tools"], ["Schedules", "schedules"]] as const) {
			await act(async () => sectionRow(title).click());
			await settle();
			expect(pageName()).toBe(`Goldie's ${named}`);
			expect(container.querySelector(".band .menu-back")?.textContent).toBe(title);
			expect(container.querySelector(".band .menu-back")?.getAttribute("aria-label")).toBe("Back to Settings");
			expect(container.querySelector(".menu-page")?.classList.contains("settings-page")).toBe(true);
			await pressBack();
			expect(pageName()).toBe("Goldie's settings");
			expect(document.activeElement).toBe(sectionRow(title));
		}
		// Back on the first page is the menu.
		await pressBack();
		expect(container.querySelector(".menu-root")).not.toBeNull();
	});

	test("each page holds what its fold held: the folders' keys, the computer's switch, the secrets at once, the grants and the ledger, the schedules", async () => {
		await openSettings(entry());
		const open = async (title: string) => {
			if (pageName() !== "Goldie's settings") await pressBack();
			await act(async () => sectionRow(title).click());
			await settle();
		};
		const buttonNamed = (name: string) => container.querySelector(`button[aria-label="${name}"]`);
		const heads = () => [...container.querySelectorAll(".menu-page :is(h3, h4).label")].map((one) => one.textContent);

		await open("Folders");
		expect(heads()).toEqual(["Workspace", "Also reads"]);
		expect(container.textContent).toContain("Main workspace");
		for (const name of ["Show the full path", "Choose another folder"]) expect(buttonNamed(name)).not.toBeNull();
		expect(container.textContent).toContain("Add a folder");

		await open("Computer");
		expect([...container.querySelectorAll("label.group-row")].some((one) => one.textContent?.startsWith("A computer of its own"))).toBe(true);

		await open("Secrets");
		// The keychain is read as the page opens: no fold to press first.
		expect(heads()).toContain("Logins and passkeys");
		expect(sentCommands).toContain("secrets.list");
		expect([...container.querySelectorAll("button[aria-expanded]")].some((one) => one.textContent?.startsWith("Logins"))).toBe(false);

		await open("Tools");
		expect(heads()).toEqual(["MCP servers", "Skills", "At its last start"]);
		// With no servers in the room there is nothing for MCP's picker to choose among: its list says so, and Skills keeps its picker.
		expect(container.textContent).toContain("No servers yetAdd one in Settings");
		expect(container.querySelectorAll(".group-row .picker, .group-row [aria-haspopup]").length).toBeGreaterThanOrEqual(1);
		expect(sentCommands).toContain("skills.list");

		await open("Schedules");
		expect(heads()).toEqual(["Schedules"]);
		expect([...container.querySelectorAll("button.group-row-add")].map((one) => one.textContent)).toEqual(["Add a schedule"]);
	});

	test("the rows' lines say what is set from what the window holds, and opening Settings asks the desk for none of it", async () => {
		const row = entry();
		const set: RosterEntry = {
			...row,
			persona: {
				...row.persona,
				folders: [{ path: "/Users/ada/House", writable: false }],
				computer: { enabled: true },
				secretGrants: [{ name: "GITHUB_LOGIN" }, { name: "NPM_TOKEN" }],
				mcpPolicy: { mode: "all", serverIds: [] },
				skillPolicy: { mode: "none", names: [] },
			},
		};
		const digest: ScheduledJob = { id: "j1", personaId: "goldie-menu", kind: "loop", prompt: "Digest", every: 7_200_000, nextAt: NOW + 3_600_000, operatorCreated: true, createdAt: 1 };
		const once: ScheduledJob = { id: "j2", personaId: "goldie-menu", kind: "schedule", prompt: "Once", nextAt: NOW + 3_600_000, operatorCreated: true, createdAt: 1 };
		await openSettings(set, [digest, once]);
		const under = (title: string) => sectionRow(title).querySelector(".menu-row-under")?.textContent;
		expect(under("Folders")).toBe("Main workspace · 1 more");
		expect(under("Computer")).toBe("On");
		expect(under("Secrets")).toBe("2 given");
		expect(under("Tools")).toBe("MCP all · Skills none");
		expect(under("Schedules")).toBe("Every 2h · 1 more");
		expect(sectionRow("Inbox").querySelector(".menu-row-under")).toBeNull();
		for (const read of ["computer.status", "computer.cookies.lends", "secrets.list", "teammate.tools", "skills.list"]) expect(sentCommands, read).not.toContain(read);

		// With nothing set, each says so plainly.
		await act(async () => root.render(null));
		await openSettings(entry());
		expect(under("Computer")).toBe("Off");
		expect(under("Secrets")).toBe("None given");
		expect(under("Schedules")).toBe("Nothing scheduled");
		expect(under("Folders")).toBe("Main workspace");
	});
});
