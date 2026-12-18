import { useSyncExternalStore } from "react";
import type { DeskLink, LinkInvited, LinkSpaces } from "./generated/contract";
import { allDesks, LOCAL_DESK, wireFor } from "./desks";

/**
 * The desks this computer's desk is linked with (ADR 0003), so their
 * teammates can see and message each other. Links are this computer's
 * desk's: it makes them, over the owner seat this window already holds on
 * the other desk, and it dials them; the other desk dials back where this
 * one can be reached. A link's channel opens and closes with
 * no event the window hears, so what is shown is asked for again every few
 * seconds while anything is showing it, and not at all otherwise.
 */

/** A legacy link without a pin belongs on its own row. */
export function matchesLink(link: DeskLink, id: string, key: string | undefined) {
	return !!key && link.deskId === id && link.key === key;
}

const identity = (id: string, key: string) => JSON.stringify([id, key]);
const sideId = (link: DeskLink) => JSON.stringify([link.deskId, link.key, link.thisDeskId, link.thisDeskKey]);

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
	const said = Object.fromEntries(next.flatMap((link) => link.key ? [[identity(link.deskId, link.key), link.name]] : []));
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
		const next = await wire.command("desks.links", {});
		if (wire !== local()) return;
		publish(next);
	} catch {
		// Reconnecting, or a core from before links: no current pins to query.
		return;
	}
	if (sideListeners.size > 0) await readOtherSides();
}

/*
 * The other side of each link to a desk this window also holds an owner seat
 * on (a server paired as owner, "Connected, as owner"): that desk's own
 * switch for this computer's desk, as that desk says it, under both pins.
 * Asked for only while Settings › Devices shows the links.
 */
let sides: Readonly<Record<string, boolean>> = {};
const sideListeners = new Set<() => void>();

/**
 * Whether this window may set a linked desk's side itself: it holds a seat there, open now, that
 * keeps the link commands. A seat paired before 0.53 keeps them; a phone's never had them.
 */
function owner(link: DeskLink) {
	if (!link.thisDeskKey || !allDesks().some((desk) => desk.kind === "remote" && desk.state === "open" && matchesLink(link, desk.id, desk.key))) return;
	const wire = wireFor(link.deskId);
	return wire.can(DESK_LINKS) ? wire : undefined;
}

async function otherSide(link: DeskLink) {
	const wire = owner(link);
	if (!wire) return;
	const theirs = await wire.command("desks.links", {});
	const row = theirs.find((one) => matchesLink(one, link.thisDeskId, link.thisDeskKey)
		&& one.thisDeskId === link.deskId && one.thisDeskKey === link.key);
	return row && wire === owner(link) ? { wire, row } : undefined;
}

/** What a seat's hello says when it keeps the link commands (`wire/seat.rs`, `Seat::capabilities`). */
const DESK_LINKS = "deskLinks";

let reading = 0;
async function readOtherSides(): Promise<void> {
	const request = ++reading;
	const next: Record<string, boolean> = {};
	for (const link of links) {
		try {
			const other = await otherSide(link);
			if (other) next[sideId(link)] = other.row.takesMessages;
		} catch {
			// Out of reach this moment: the row says only this side.
		}
	}
	if (request !== reading || JSON.stringify(next) === JSON.stringify(sides)) return;
	sides = next;
	for (const listener of sideListeners) listener();
}

/**
 * Each owned linked desk's own side of its link with this computer's desk,
 * by both pins: present only where this window can set both sides.
 */
export function useOwnedSides() {
	const snapshot = useSyncExternalStore(
		(listener) => {
			sideListeners.add(listener);
			// The link subscription refreshes both sides from a fresh local list.
			return () => sideListeners.delete(listener);
		},
		() => sides,
	);
	return (link: DeskLink) => owner(link) ? snapshot[sideId(link)] : undefined;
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

function requiredKey(key: string | undefined): string {
	if (!key) throw new Error("The desk changed. Check Devices again.");
	return key;
}

/** Links this computer's desk with a desk this window is connected to. */
export async function linkDesk(deskId: string, key: string | undefined, expected: LinkSpaces): Promise<void> {
	const wire = local();
	if (wire === null) throw new Error("Only a window on this computer's desk can link it with another.");
	await wire.command("desks.link", { deskId, key: requiredKey(key), expected });
	await readDeskLinks();
}

/**
 * Links this computer's desk with the desk that made `link`, a desk
 * invitation. The link opens once that desk's person confirms the code
 * answered here, which both desks show.
 */
export async function linkDeskWith(link: string): Promise<LinkInvited> {
	const wire = local();
	if (wire === null) throw new Error("Open this computer's desk");
	const invited = await wire.command("desks.link_with", { link });
	await readDeskLinks();
	return invited;
}

/** Ends a link, here and on the other desk. */
export async function unlinkDesk(deskId: string, key: string | undefined): Promise<void> {
	const wire = local();
	if (wire === null) throw new Error("Only a window on this computer's desk can end its links.");
	await wire.command("desks.unlink", { deskId, key: key ?? "" });
	await readDeskLinks();
}

/**
 * This computer's desk's side of a link's "Allow cross-desk communications".
 * Off sends that desk nothing and takes nothing from it, and keeps what is
 * held; on again, it applies, and the desk asks the other to turn its side
 * on too.
 */
export async function takeMessages(deskId: string, key: string | undefined, on: boolean): Promise<void> {
	const wire = local();
	if (wire === null) throw new Error("Only a window on this computer's desk can change its links.");
	await wire.command("desks.take_messages", { deskId, key: requiredKey(key), on });
	await readDeskLinks();
}

/**
 * Both sides of a link at once, from a window that holds an owner seat on
 * the other desk too: that desk's side over the owner seat there, under its
 * own check, then this one; neither asks the other, since the person set
 * both.
 */
export async function setBothSides(link: DeskLink, on: boolean): Promise<void> {
	const wire = local();
	if (wire === null) throw new Error("Only a window on this computer's desk can change its links.");
	const checkLocal = async () => {
		const current = await wire.command("desks.links", {});
		if (wire !== local() || !link.key || !link.thisDeskKey || !current.some((row) => sideId(row) === sideId(link))) {
			throw new Error("The link changed. Check Devices again.");
		}
	};
	const here = async () => {
		await checkLocal();
		return wire.command("desks.take_messages", { deskId: link.deskId, key: requiredKey(link.key), on, quiet: true });
	};
	const there = async () => {
		const other = await otherSide(link);
		if (!other || other.wire !== owner(link)) throw new Error("The link changed. Check Devices again.");
		return other.wire.command("desks.take_messages", { deskId: link.thisDeskId, key: requiredKey(link.thisDeskKey), on, quiet: true });
	};
	// Off holds on this side alone, so it goes first: the other desk out of reach must never leave this
	// side on. On is safe the other way, as this side stays off until the other is on. A failure of the
	// second is told, and the first stands; the row then says which side is still on.
	try {
		if (on) {
			await checkLocal();
			await there();
			await here();
		} else {
			await here();
			await there();
		}
	} finally {
		await readDeskLinks();
	}
}

/** The person's answer to a linked desk's ask, on the desk whose card it is: Allow turns its side on. */
export async function answerComms(onDesk: string, deskId: string, key: string | undefined, allow: boolean, seen?: ReturnType<typeof wireFor>): Promise<void> {
	const wire = wireFor(onDesk);
	if (seen && seen !== wire) throw new Error("The desk changed. Check Devices again.");
	await wire.command("desks.answer_comms", { deskId, key: requiredKey(key), allow });
	if (onDesk === LOCAL_DESK) await readDeskLinks();
}

/** What a link's switch row says and does. */
export type LinkComms = {
	/** The switch means both sides: this window can set the other's too. */
	both: boolean;
	checked: boolean;
	/** On here and nothing can cross yet: drawn on a neutral track, never the accent. */
	pending: boolean;
	/** Where it stands, in at most five words, when that is not plain on. */
	detail?: string;
	tone?: "warn" | "danger";
	/** The other desk's ask waits on the person here: the row answers it, Allow or Deny, in place of the switch. */
	asks: boolean;
};

/**
 * A link's switch, from this desk's side, the other desk's as it said it,
 * and, where this window holds an owner seat there, that desk's own side
 * (`theirs`). `here` names this computer ("This Mac"). The accent is drawn
 * only when both sides are on: on here with the other side off, or waiting
 * on it, is on in the pending look.
 */
export function linkComms(link: DeskLink, theirs: boolean | undefined, here: string): LinkComms {
	const mine = link.takesMessages;
	const row = (checked: boolean, detail?: string, more: Partial<LinkComms> = {}): LinkComms => ({
		both: false,
		checked,
		pending: false,
		asks: false,
		...(detail === undefined ? {} : { detail }),
		...more,
	});
	if (theirs !== undefined) {
		const detail = mine && theirs ? undefined : !mine && !theirs ? "Off on both desks" : `${mine ? link.name : here} off · sets both`;
		return row(mine && theirs, detail, { both: true });
	}
	if (!mine) {
		if (link.asked) return row(false, `${link.name} is asking`, { tone: "warn", asks: true });
		if (link.theirSide === "declined") return row(false, `${link.name} declined`, { tone: "danger" });
		return row(false, "Nothing in or out");
	}
	// On again by the person after a no: on here, not live, and the no still stands there for its day
	// (this desk's ask waits it out, and goes by itself once it is over).
	if (link.theirSide === "declined") return row(true, `${link.name} declined`, { pending: true, tone: "danger" });
	if (link.asking || link.theirSide === "asked") return row(true, `Waiting on ${link.name}`, { pending: true });
	if (link.theirSide === "off") return row(true, `Off on ${link.name}`, { pending: true });
	return row(true);
}

/**
 * Names a linked desk here, as the rail, the cards and every sentence on
 * this desk say it; an empty name gives it back its own.
 */
export async function renameDesk(deskId: string, key: string | undefined, name: string): Promise<void> {
	const wire = local();
	if (wire === null) throw new Error("Only a window on this computer's desk can change its links.");
	await wire.command("desks.rename", { deskId, key: requiredKey(key), name });
	await readDeskLinks();
}

/**
 * Each linked desk's name as this computer's desk shows it, by id and key, as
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

/** The same names, read once, for words made outside a component (deskWords.ts). */
export function linkNamesNow(): Readonly<Record<string, string>> {
	return keptNames();
}

/**
 * A desk's own name as a tag: a host name reads by its first label
 * (s223265.example.net is s223265), any other name, and an address of
 * numbers, as it is. The desk's own rule, word for word (`linked::short_desk_name`).
 */
export function shortDeskName(name: string): string {
	const labels = name.split(".");
	const host = labels.length > 1 && labels.every((label) => /^[A-Za-z0-9-]+$/.test(label));
	const numbers = labels.every((label) => /^[0-9]*$/.test(label));
	return host && !numbers ? (labels[0] ?? name) : name;
}

/**
 * What the desk calls each of its links, by desk id, from the link records
 * as its room keeps them: the person's name for one, else its own cut short,
 * or whole when another link here goes by that short name too, whatever the
 * case, so no two read as one. The desk's own rule (`linked::read`), applied
 * to the same records, so a card never names a desk otherwise than its row.
 */
export function linkNamesFrom(records: readonly { deskId: string; name: string; called?: string | undefined }[]): Map<string, string> {
	const shown = (record: { name: string; called?: string | undefined }) => (record.called !== undefined && record.called !== "" ? record.called : shortDeskName(record.name));
	const names = new Map<string, string>();
	for (const record of records) {
		const short = shortDeskName(record.name);
		const shortened = (record.called === undefined || record.called === "") && short !== record.name;
		const clash = shortened && records.some((other) => other.deskId !== record.deskId && shown(other).toLowerCase() === short.toLowerCase());
		names.set(record.deskId, clash ? record.name : shown(record));
	}
	return names;
}

/**
 * The small tag a desk goes by in the rail and on a teammate's card: what
 * this computer's desk calls a linked one (`names`, from `useLinkNames`),
 * else its own name cut short.
 */
export function deskTagName(desk: { id: string; name: string; key?: string } | undefined, names: Readonly<Record<string, string>>): string {
	if (desk === undefined) return "";
	return (desk.key ? names[identity(desk.id, desk.key)] : undefined) ?? shortDeskName(desk.name);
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

/** What a link to a desk on 0.52 or older says, and a desk this window will not open. */
export const OUTDATED = "Update that desk first";

/** How a link is doing, in a few words for a menu or a row. */
export function linkWords(link: DeskLink): string {
	if (link.state === "connected") return "Teammates linked";
	// Kept, and stopped until that desk is on 0.53 (task-606, version floor).
	if (link.state === "outdated") return OUTDATED;
	if (link.error) return `Linked, can't reach it: ${link.error}`;
	// A desk that dials (it made the link, or the desk that did said where to dial it back) says
	// "reconnecting"; one that only waits to be dialled would say it was trying, so it is asleep,
	// the word a sending teammate is told for the same state.
	return link.dials ? "Linked, reconnecting…" : "Linked, asleep";
}
