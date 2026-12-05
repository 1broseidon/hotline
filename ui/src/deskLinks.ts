import { useSyncExternalStore } from "react";
import type { DeskLink } from "./generated/contract";
import { allDesks, LOCAL_DESK, wireFor } from "./desks";

/**
 * The desks this computer's desk is linked with (ADR 0003), so their
 * teammates can see and message each other. Links are this computer's
 * desk's: it makes them, over the owner seat this window already holds on
 * the other desk, and it dials them. A link's channel opens and closes with
 * no event the window hears, so what is shown is asked for again every few
 * seconds while anything is showing it, and not at all otherwise.
 */

let links: DeskLink[] = [];
const listeners = new Set<() => void>();
/** Who hears only the links' names, and never makes anything ask (`useLinkNames`). */
const nameListeners = new Set<() => void>();
/** Where the window keeps each linked desk's name, so the rail says it from the start without asking. */
const NAMES_KEY = "hotline.desk.linkNames";
let names: Readonly<Record<string, string>> | null = null;

function keptNames(): Readonly<Record<string, string>> {
	if (names !== null) return names;
	try {
		const parsed: unknown = JSON.parse(globalThis.localStorage?.getItem(NAMES_KEY) ?? "{}");
		names = typeof parsed === "object" && parsed !== null && !Array.isArray(parsed) ? (parsed as Record<string, string>) : {};
	} catch {
		names = {};
	}
	return names;
}

/** The names the links just said, kept, and told to whoever shows them. */
function keepNames(next: DeskLink[]) {
	const said = Object.fromEntries(next.map((link) => [link.deskId, link.name]));
	if (JSON.stringify(said) === JSON.stringify(keptNames())) return;
	names = said;
	try {
		globalThis.localStorage?.setItem(NAMES_KEY, JSON.stringify(said));
	} catch {
		// Quota, private mode: this session still has them.
	}
	for (const listener of nameListeners) listener();
}
let timer: ReturnType<typeof setInterval> | null = null;
const EVERY_MS = 4000;

/**
 * Tells the listeners only when the links changed. The answer is a new list
 * every time it is asked for, and an idle window asks every few seconds: a
 * render for each would wake the page for nothing.
 */
function publish(next: DeskLink[]) {
	keepNames(next);
	if (JSON.stringify(next) === JSON.stringify(links)) return;
	links = next;
	for (const listener of listeners) listener();
}

function local() {
	return allDesks().some((desk) => desk.id === LOCAL_DESK) ? wireFor(LOCAL_DESK) : null;
}

/** Asks this computer's desk again. A refusal leaves what it last said. */
async function readDeskLinks(): Promise<void> {
	const wire = local();
	if (wire === null) {
		publish([]);
		return;
	}
	try {
		publish(await wire.command("desks.links", {}));
	} catch {
		// Reconnecting, or a core from before links: nothing new to say.
	}
}

function subscribe(listener: () => void) {
	listeners.add(listener);
	if (timer === null) {
		void readDeskLinks();
		timer = setInterval(() => void readDeskLinks(), EVERY_MS);
	}
	return () => {
		listeners.delete(listener);
		if (listeners.size === 0 && timer !== null) {
			clearInterval(timer);
			timer = null;
		}
	};
}

const unwatched = () => () => {};

/**
 * The links, asked for again every few seconds while `watching`. A caller
 * that shows them only some of the time (a menu while it is open) watches
 * only then, and reads what was last said otherwise.
 */
export function useDeskLinks(watching = true): DeskLink[] {
	return useSyncExternalStore(watching ? subscribe : unwatched, () => links);
}

/** Links this computer's desk with a desk this window is connected to. */
export async function linkDesk(deskId: string): Promise<void> {
	const wire = local();
	if (wire === null) throw new Error("Only a window on this computer's desk can link it with another.");
	await wire.command("desks.link", { deskId });
	await readDeskLinks();
}

/** Ends a link, here and on the other desk. */
export async function unlinkDesk(deskId: string): Promise<void> {
	const wire = local();
	if (wire === null) throw new Error("Only a window on this computer's desk can end its links.");
	await wire.command("desks.unlink", { deskId });
	await readDeskLinks();
}

/**
 * The person's switch for a link: whether this computer's desk takes the
 * other desk's teammates' messages. Off turns each one away and keeps what
 * waits; on again, it applies.
 */
export async function takeMessages(deskId: string, on: boolean): Promise<void> {
	const wire = local();
	if (wire === null) throw new Error("Only a window on this computer's desk can change its links.");
	await wire.command("desks.take_messages", { deskId, on });
	await readDeskLinks();
}

/**
 * Names a linked desk here, as the rail, the cards and every sentence on
 * this desk say it; an empty name gives it back its own.
 */
export async function renameDesk(deskId: string, name: string): Promise<void> {
	const wire = local();
	if (wire === null) throw new Error("Only a window on this computer's desk can change its links.");
	await wire.command("desks.rename", { deskId, name });
	await readDeskLinks();
}

/**
 * Each linked desk's name as this computer's desk shows it, by desk id, as
 * last said: the person's name for it, else its own cut short. Reading
 * these asks the desk nothing; whoever shows the links refreshes them.
 */
export function useLinkNames(): Readonly<Record<string, string>> {
	return useSyncExternalStore(
		(listener) => {
			nameListeners.add(listener);
			return () => nameListeners.delete(listener);
		},
		keptNames,
	);
}

/** A desk's own name as a tag: a host name reads by its first label (s223265.example.net is s223265), any other name as it is. */
export function shortDeskName(name: string): string {
	return /^[\w-]+(\.[\w-]+)+$/.test(name) ? (name.split(".")[0] ?? name) : name;
}

/**
 * The small tag a desk goes by in the rail and on a teammate's card: what
 * this computer's desk calls a linked one (`names`, from `useLinkNames`),
 * else its own name cut short.
 */
export function deskTagName(desk: { id: string; name: string } | undefined, names: Readonly<Record<string, string>>): string {
	if (desk === undefined) return "";
	return names[desk.id] ?? shortDeskName(desk.name);
}

/**
 * A teammate on a linked desk, by its `deskId/personaId`, as "Lou on
 * grizzly", or as no longer on that desk once its desk stops publishing it;
 * nothing for any other id.
 */
export function linkedTeammateName(id: string, links: readonly DeskLink[]): string | undefined {
	const at = id.indexOf("/");
	if (at < 1) return undefined;
	const link = links.find((one) => one.deskId === id.slice(0, at));
	if (link === undefined) return undefined;
	const teammate = link.teammates.find((one) => one.personaId === id.slice(at + 1));
	return teammate === undefined ? `A teammate no longer on ${link.name}` : `${teammate.name} on ${link.name}`;
}

/** How a link is doing, in a few words for a menu or a row. */
export function linkWords(link: DeskLink): string {
	if (link.state === "connected") return "Teammates linked";
	if (link.error) return `Linked, can't reach it: ${link.error}`;
	// The desk that made the link dials it again; the other only waits to be dialled, so "reconnecting"
	// would say it was trying. Asleep is the word a sending teammate is told for the same state.
	return link.dials ? "Linked, reconnecting…" : "Linked, asleep";
}
