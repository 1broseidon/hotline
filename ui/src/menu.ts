import { useEffect, useMemo, useState } from "react";
import type { BrowserView, ScheduleEntry, SessionProcess, ThreadSummary } from "./generated/contract";
import type { InboxTab } from "./components/InboxPane";
import type { ThreadRef } from "./components/Transcript";
import { processLabel } from "./activity";
import { withTurns } from "./dock";
import { useInboxWork } from "./inbox";
import { type ListItem, listItems, markOf } from "./threadList";
import { clockWords } from "./threadKinds";
import { nameIn, useJobs, useThreadRows } from "./threadRows";
import type { RosterEntry } from "./wire";

/*
 * The conversation's menu, as the phone has it (hotline-mobile
 * conversation-menu.ts, 157cf7d): the conversation's one right-hand pane,
 * opened by the count key in its band. It lists the threads going now under
 * the conversation as a quiet tree, then the rows (Computer or Browser,
 * Search, Files and links, Settings), and the Agent row and its plan at its foot. Its
 * rows open pages inside it. A row whose feature this teammate does not have
 * is left out, never drawn dead.
 */

/**
 * A page of the menu, in the menu's place at its width, with a screen's
 * header and Back to the menu (owner's answers 4, 5 and 7): the agents
 * (`agents`; Other agents under it, `others`) and the agent in use under
 * them (`model`), the teammate's Settings, a turn's path and steps, All threads,
 * the teammate's inbox or one item in it (`from`: the page Back goes to,
 * when it is not the menu), Search in the conversation, and its Files and
 * links. Settings has pages of its own under its first one (`section`);
 * the line under a change on one of them opens the first page on its
 * Permissions › Collaboration (`collaboration`).
 */
export type MenuPage =
	| { kind: "agents"; others?: true }
	| { kind: "model" }
	| { kind: "search"; query?: string }
	| { kind: "files"; tab?: "files" | "links" }
	| { kind: "settings"; section?: SettingsSection; collaboration?: true }
	| { kind: "path"; personaId: string; blockId: string | null; stepId?: string }
	| { kind: "threads" }
	| { kind: "inbox"; item?: string; tab?: InboxTab; query?: string; from?: MenuPage };

/**
 * The pages under a teammate's Settings, each a row on its first page that
 * opens it in the menu's place, as Search opens from the menu. Back on one
 * is Settings' first page, not the menu.
 */
export type SettingsSection = "folders" | "computer" | "secrets" | "tools" | "schedules";

/** Escape or Back on a page: the page it came from, else the menu (null). */
export const pageBack = (page: MenuPage): MenuPage | null => {
	// The agent's page is under the menu; the list of agents opens from its
	// Change agent row and goes back to it, and Other agents is under the list.
	if (page.kind === "model") return null;
	if (page.kind === "agents") return page.others === true ? { kind: "agents" } : { kind: "model" };
	if (page.kind === "settings") return page.section !== undefined ? { kind: "settings" } : null;
	if (page.kind !== "inbox") return null;
	return page.from !== undefined ? page.from : page.item !== undefined ? { kind: "inbox" } : null;
};

/** Settings' first page is on screen: what the name pill and the Teammate chord compare with, a page under it being somewhere else. */
export const onSettingsFirst = (page: MenuPage | null): boolean => page?.kind === "settings" && page.section === undefined;

/** How many threads stand under the conversation before "All threads" takes the rest. */
export const MENU_THREADS = 5;

/** One thread under the conversation in the menu's tree. */
export type MenuThread = {
	/** `side:s1`, `run:r1`, `process:p1`: the Threads list's own key, or a command's. */
	key: string;
	title: string;
	/** Where it stands: "Working · 2:41 PM", "Helper · Working", "Needs you · 2:38 PM", "Job · Running". */
	under: string;
	/** A turn of it is running now: the accent dot. */
	live: boolean;
	/** It waits on the person: its line in amber. */
	needs: boolean;
	/** What a press opens: a thread in the conversation's place, or a command's card. */
	open?: ThreadRef;
	processId?: string;
};

/** What the menu's tree and its key are read from. */
export type MenuThreads = {
	rows: MenuThread[];
	/** The teammate has threads the tree leaves out: All threads lists them. */
	more: boolean;
	/**
	 * The count on the key: the threads with a turn running and nothing waiting
	 * on the person, and the commands left running, each as its tree row's
	 * `live` says (owner, 2026-11-30: the key's number matches the live rows the
	 * menu shows, so a command counts as a thread does).
	 */
	running: number;
	/** A thread waits on the person: the key's amber mark. */
	waiting: boolean;
};

/**
 * The threads the menu lists: what is going now and nothing else. A thread
 * working or waiting on the person, a job in the middle of a run, and the
 * thread on screen (so the menu always says where the person is), at most
 * `cap` of them; the commands the teammate left running come after them,
 * always. What is parked or ended is behind All threads (owner's phone,
 * 2026-11-27: five parked threads from days ago filled the menu).
 */
export function menuThreads({
	items,
	rows,
	processes,
	current,
	now,
	cap = MENU_THREADS,
}: {
	/** The teammate's Threads list rows (`listItems`), newest first. */
	items: readonly ListItem[];
	/** The listed threads, for when each started. */
	rows: readonly ThreadSummary[];
	processes?: readonly SessionProcess[] | undefined;
	/** The thread on screen, by its list key (`side:s1`); none is the conversation. */
	current: string | null;
	now: number;
	cap?: number;
}): MenuThreads {
	const threads = items.filter((item) => item.kind !== "note" && item.open !== undefined);
	const here = (item: ListItem) => item.id === current;
	// What waits on the person is listed even once it ended: a job's question outlives its run (threadList.ts, jobItem).
	const going = threads.filter((item) => item.waiting || (!item.ended && item.live) || here(item));
	const shown = going.slice(0, cap);
	// The one on screen is listed even past the cap.
	const onScreen = going.find(here);
	if (onScreen !== undefined && !shown.includes(onScreen)) shown[shown.length - 1] = onScreen;
	const started = (item: ListItem) => rows.find((row) => `${row.thread.kind}:${row.thread.key}` === item.id)?.startedAt ?? item.at;
	const tree: MenuThread[] = shown.map((item) => ({
		key: item.id,
		title: item.title,
		under: underOf(item, started(item), now),
		live: item.live && !item.waiting,
		needs: item.waiting,
		...(item.open !== undefined ? { open: item.open } : {}),
	}));
	const commands: MenuThread[] = (processes ?? []).map((process) => ({
		key: `process:${process.id}`,
		title: processLabel(process.title),
		under: process.state === "running" ? "Command · Running" : "Command",
		live: process.state === "running",
		needs: false,
		processId: process.id,
	}));
	return {
		rows: [...tree, ...commands],
		more: threads.length > shown.length,
		// Read from the rows' own `live` for the commands, so the key and the tree cannot disagree.
		running: threads.filter((item) => item.live && !item.waiting).length + commands.filter((command) => command.live).length,
		waiting: threads.some((item) => item.waiting),
	};
}

/** A tree row's line: a work thread by its state and when it started, any other by its kind and state. */
function underOf(item: ListItem, startedAt: number, now: number): string {
	const state = item.waiting ? "Needs you" : item.live ? (item.kind === "job" ? "Running" : "Working") : item.ended ? "Ended" : "Open";
	if (item.kind === "work") return `${state} · ${clockWords(startedAt, now)}`;
	return `${markOf(item.kind).word} · ${state}`;
}

/** The menu's tree for one teammate, read from the same rows the Threads list reads. */
export function useMenuThreads(entry: RosterEntry, roster: readonly RosterEntry[], current: string | null): MenuThreads {
	const { rows: listed } = useThreadRows(entry);
	const jobs = useJobs(entry.persona.id);
	const work = useInboxWork(entry.persona.id);
	return useMemo(() => {
		const personaId = entry.persona.id;
		const rows = withTurns(listed, [...roster], personaId);
		const nameOf = (id: string) => nameIn(roster, listed, id);
		const items = listItems({ rows, runs: entry.subagents ?? [], jobs: jobs as ScheduleEntry[], asides: [], listedFor: personaId, nameOf, personName: "", now: Date.now(), inboxWork: work });
		return menuThreads({ items, rows, processes: entry.session.processes, current, now: Date.now() });
	}, [listed, roster, entry, jobs, work, current]);
}

/** How long after the teammate's last move its browser reads as in use, as the PIP lingers. */
export const BROWSER_LINGER_MS = 45_000;

/**
 * The Browser row's line, for a teammate with its desk browser and no
 * computer, as the phone's menu says it (hotline-mobile menuActions and
 * browserKeyState): "Needs you" in amber, with what for, while the browser
 * waits on the person; "In use" in the accent while the teammate is using it
 * or the person has it; nothing otherwise. Null while it has no browser this
 * run: no row.
 */
export function browserLine(view: BrowserView | undefined, now: number): { under?: string; tone?: "needs" | "lit" } | null {
	if (view === undefined) return null;
	if (view.needs !== undefined) return { under: view.needs !== "" ? `Needs you · ${view.needs}` : "Needs you", tone: "needs" };
	if (view.phase === "person" || now - view.activeAt < BROWSER_LINGER_MS) return { under: "In use", tone: "lit" };
	return {};
}

/** The Browser row's line as of now: an "In use" goes quiet by itself once the teammate's last move has lingered. */
export function useBrowserLine(view: BrowserView | undefined): ReturnType<typeof browserLine> {
	const [, tick] = useState(0);
	const until = view === undefined || view.needs !== undefined || view.phase === "person" ? null : view.activeAt + BROWSER_LINGER_MS;
	useEffect(() => {
		if (until === null) return;
		const left = until - Date.now();
		if (left <= 0) return;
		const timer = setTimeout(() => tick((n) => n + 1), left + 50);
		return () => clearTimeout(timer);
	}, [until]);
	return browserLine(view, Date.now());
}

/** A thread's key as the Threads list keys its row. */
export const threadKey = (open: ThreadRef | null | undefined): string | null => (open == null ? null : `${open.thread.kind}:${open.thread.key}`);

/*
 * Whether the menu stands open beside a wide window's conversation: the
 * person's to open and close, and the window's to remember across launches
 * (owner's answer 2, 2026-11-29). A narrow window lays it over the
 * conversation for a moment instead, and never remembers that.
 */
const OPEN_KEY = "hotline.menu.open";

export function loadMenuOpen(storage: Pick<Storage, "getItem"> | undefined = safeStorage()): boolean {
	try {
		return storage?.getItem(OPEN_KEY) === "1";
	} catch {
		return false;
	}
}

export function saveMenuOpen(open: boolean, storage: Pick<Storage, "setItem"> | undefined = safeStorage()): void {
	try {
		storage?.setItem(OPEN_KEY, open ? "1" : "0");
	} catch {
		// Quota, private mode: the next launch opens with the menu closed.
	}
}

function safeStorage(): Storage | undefined {
	try {
		return typeof localStorage === "undefined" ? undefined : localStorage;
	} catch {
		return undefined;
	}
}

/** Under this the menu lies over the conversation instead of beside it (A5). */
const SLIM = "(max-width: 899px)";

/** Whether the window is too narrow to keep the menu beside the conversation. */
export function useSlimWindow(): boolean {
	const [slim, setSlim] = useState(() => window.matchMedia(SLIM).matches);
	useEffect(() => {
		const query = window.matchMedia(SLIM);
		const update = () => setSlim(query.matches);
		update();
		query.addEventListener("change", update);
		return () => query.removeEventListener("change", update);
	}, []);
	return slim;
}

/** Closing a menu or a page puts focus back where it was before it opened,
 * the way a menu does; when that is gone with it, on what `fallback` names. */
export function useFocusReturn(fallback?: () => HTMLElement | null | undefined) {
	// biome-ignore lint/correctness/useExhaustiveDependencies: what had focus is read once, when it opens.
	useEffect(() => {
		const before = document.activeElement as HTMLElement | null;
		return () => {
			if (before?.isConnected && before !== document.body) {
				before.focus();
				return;
			}
			// The element it came from went with it: wait for what replaces it.
			const later = typeof requestAnimationFrame === "function" ? requestAnimationFrame : (run: () => void) => setTimeout(run, 0);
			later(() => {
				// The window may be gone by then (a test's page torn down, the app closing).
				if (typeof document === "undefined") return;
				if (document.activeElement === null || document.activeElement === document.body) fallback?.()?.focus();
			});
		};
	}, []);
}
