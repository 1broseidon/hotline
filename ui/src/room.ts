import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import type { Calendar, CalendarDay, Persona, ScheduledJob } from "./generated/contract";
import { mcpServersFrom, type McpServer } from "./mcp";
import { linkNamesFrom } from "./deskLinks";
import { activeDeskId, wireFor } from "./desks";

/**
 * The room stream, as the window reads it.
 *
 * Settings and jobs are both events on `room`, folded by id. A delete is a
 * tombstone of the same kind, so a snapshot already has the latest word and
 * a live event either replaces the row or takes it away. Calling
 * `schedule.list` would be a second copy of the same fold, and would still
 * have to listen for room events to stay true.
 */

/** A chapter closes after this many idle hours unless someone has set another. */
export const DEFAULT_IDLE_HOURS = 8;
/** How many days a closed message between teammates is kept before Hotline removes it (`inboxKeepDays`). */
export const DEFAULT_KEEP_DAYS = 30;
/** How many quiet turns a teammate may begin in an hour before it is paused with a card (`quietTurnsPerHour`). */
export const DEFAULT_QUIET_TURNS = 20;

/**
 * One line on the room stream. Settings are `kind: "setting"` (`id` the key,
 * `value` the value). Jobs are `kind: "schedule"`; that is the stream's
 * kind, not the job's, and a loop is recovered from `every`.
 */
type RoomItem = {
	kind?: string;
	id?: string;
	value?: unknown;
	deleted?: boolean;
	personaId?: string;
	when?: number;
	every?: number;
	calendar?: unknown;
	prompt?: string;
	quiet?: boolean;
	operatorCreated?: boolean;
	pausedOnMove?: boolean;
	dispatching?: number;
	nextAt?: number;
	createdAt?: number;
	endedAt?: number;
	awaiting?: unknown;
	fromItem?: unknown;
	/** On a `desk_link`: the linked desk, its own name, the person's name for it, and when its ask came. */
	deskId?: string;
	key?: string;
	name?: string;
	called?: string;
	askedAt?: number;
	/** On a `persona`: when it was archived, while it is. */
	archivedAt?: number;
};

/** A teammate the desk keeps and no roster lists, and when it was archived. */
export type ArchivedTeammate = { persona: Persona; archivedAt: number };

/**
 * One subscription to the room for the whole window, shared by every hook
 * below. Each hook used to subscribe on its own, so the window held four to
 * seven copies of the same stream, each downloading and folding the room's
 * snapshot, and opening Settings subscribed again. Now the first reader
 * opens it and the last one closes it; a reconnect's fresh snapshot replaces
 * the fold rather than merging into it.
 */
type RoomState = {
	settings: Map<string, RoomItem>;
	jobs: ScheduledJob[];
	/** Goes up whenever the room's model choices may have changed. */
	modelsRevision: number;
	/** Goes up whenever a teammate's shared cookies or the cookie sources change. */
	cookiesRevision: number;
	/** Identity of the room-wide read cache; unobserved rooms must reload. */
	readEpoch: { ready: boolean };
	/** The desk's links (`desk_link`), by id: an ask from one waits on the person where it has `askedAt`. */
	links: Map<string, RoomItem>;
	/** The archived teammates, the one archived last first. */
	archived: ArchivedTeammate[];
};

/** One desk's room, folded. Each desk in the window has its own. */
function roomOf(connection: ReturnType<typeof wireFor>) {
	let state: RoomState = { settings: new Map(), jobs: [], modelsRevision: 0, cookiesRevision: 0, readEpoch: { ready: false }, links: new Map(), archived: NONE_ARCHIVED };
	const listeners = new Set<() => void>();
	let readers = 0;
	let unsub: (() => void) | null = null;

	const set = (next: Partial<RoomState>) => {
		state = { ...state, ...next };
		for (const listener of listeners) listener();
	};

	const open = () => {
		const unwatch = connection.onConnection((status) => {
			if (status !== "open") set({ readEpoch: { ready: false } });
		});
		const unsubscribe = connection.subscribe<RoomItem>("room", {
			snapshot: (items) => set({
				settings: takeKind(items, "setting"), jobs: takeJobs(items),
				readEpoch: { ready: true }, links: takeKind(items, "desk_link"), archived: takeArchived(items),
			}),
			event: (item) => {
				const next: Partial<RoomState> = {};
				if (item.kind === "setting" && typeof item.id === "string") {
					const settings = new Map(state.settings);
					settings.set(item.id, item);
					next.settings = settings;
				}
				if (item.kind === "schedule" && typeof item.id === "string") {
					const id = item.id;
					const without = state.jobs.filter((job) => job.id !== id);
					const job = item.deleted ? null : jobFromEvent(item);
					next.jobs = job ? sortJobs([...without, job]) : without;
				}
				// lastModelId and effortByModel record ordinary model use, not a changed catalogue.
				if (changesModels(item) || (item.kind === "setting" && item.id !== "lastModelId" && item.id !== "effortByModel")) {
					next.readEpoch = { ready: true };
				}
				if (changesModels(item)) next.modelsRevision = state.modelsRevision + 1;
				if (item.kind === "desk_link" && typeof item.id === "string") {
					const links = new Map(state.links);
					links.set(item.id, item);
					next.links = links;
				}
				if (item.kind === "persona" && typeof item.id === "string") {
					// Only an archive, a restore or a removal of an archived teammate moves this list; a teammate on the team is the roster's.
					const without = state.archived.filter((one) => one.persona.id !== item.id);
					const one = archivedFrom(item);
					if (one !== null || without.length !== state.archived.length) next.archived = one === null ? without : sortArchived([one, ...without]);
				}
				if (item.kind === "cookie_lend" || item.kind === "cookie_sources" || item.kind === "cookie-imports") {
					next.cookiesRevision = state.cookiesRevision + 1;
				}
				if (Object.keys(next).length > 0) set(next);
			},
		});
		return () => {
			unsubscribe();
			unwatch();
		};
	};

	return {
		subscribe(listener: () => void) {
			listeners.add(listener);
			if (readers++ === 0) unsub = open();
			return () => {
				listeners.delete(listener);
				if (--readers === 0) {
					unsub?.();
					unsub = null;
					state = { ...state, readEpoch: { ready: false } };
				}
			};
		},
		snapshot: () => state,
	};
}

const rooms = new WeakMap<ReturnType<typeof wireFor>, ReturnType<typeof roomOf>>();

function roomFor(deskId: string) {
	const connection = wireFor(deskId);
	let one = rooms.get(connection);
	if (one === undefined) {
		one = roomOf(connection);
		rooms.set(connection, one);
	}
	return one;
}

/** The active desk's room. Switching desks remounts what reads it. */
function useRoom<T>(pick: (state: RoomState) => T): T {
	const room = roomFor(activeDeskId() ?? "");
	return useSyncExternalStore(room.subscribe, () => pick(room.snapshot()));
}

const pickSettings = (state: RoomState) => state.settings;
const pickJobs = (state: RoomState) => state.jobs;
const pickReadEpoch = (state: RoomState) => state.readEpoch;

/** Shared reads follow the room subscription, including its reconnect snapshots. */
export function useRoomReadEpoch(): { ready: boolean } {
	return useRoom(pickReadEpoch);
}

const pickModelsRevision = (state: RoomState) => state.modelsRevision;
/**
 * A count that moves when any teammate's shared cookies change, to read
 * them again. Nought where no desk is open, which has no room to follow.
 */
export function useCookiesRevision(): number {
	const deskId = activeDeskId();
	const room = deskId === null ? null : roomFor(deskId);
	const read = () => room?.snapshot().cookiesRevision ?? 0;
	return useSyncExternalStore(room?.subscribe ?? noRoom, read, read);
}

/** The person's name from Settings, or "" while they have not given one. */
export function usePersonName(): string {
	return stringSetting(useRoom(pickSettings).get("personName"), "");
}

/**
 * The person's accent as the room keeps it, or undefined until the room has
 * answered, so a window keeps the one it opened in rather than flashing mint.
 */
export function useAccent(): string | undefined {
	const ready = useRoom(pickReadEpoch).ready;
	const accent = stringSetting(useRoom(pickSettings).get("accent"), "mint");
	return ready ? accent : undefined;
}

/**
 * Whether the desk reads the pages agents link to, for a card, its picture
 * and the site's icon: on unless the person turned it off. Undefined until
 * the room has answered, so a window asks for none before it knows, and
 * keeps drawing what it has while a reconnect reads the room again. Off,
 * the window draws none of them and asks the desk for none.
 */
export function useLinkPreviews(): boolean | undefined {
	// A card or an icon can be drawn where no desk is open, which has no room to ask.
	const deskId = activeDeskId();
	const room = deskId === null ? null : roomFor(deskId);
	const read = () => (room === null ? undefined : linkPreviewsOf(room.snapshot()));
	return useSyncExternalStore(room?.subscribe ?? noRoom, read, read);
}

const noRoom = () => () => {};

function linkPreviewsOf(state: RoomState): boolean | undefined {
	const on = booleanSetting(state.settings.get("linkPreviews"), true);
	return state.readEpoch.ready || !on ? on : undefined;
}

/** The room's settings over their defaults. */
export function useRoomSettings(): {
	personName: string;
	accent: string;
	chapterIdleHours: number;
	inboxKeepDays: number;
	quietTurnsPerHour: number;
	/** Days of no activity after which a teammate is archived; null is never. */
	archiveAfterDays: number | null;
	linkPreviews: boolean;
	defaultBackendId: string;
	defaultModelId: string | null;
	lastModelId: string | null;
	mcpServers: McpServer[];
	enabledModels: Record<string, string[]>;
	computerRuntime: string | null;
	computerImage: string | null;
	skillsHome: string | null;
} {
	const events = useRoom(pickSettings);
	const enabledModels = useMemo(() => enabledModelsSetting(events.get("enabledModels")), [events]);
	const mcpServers = useMemo(() => listSetting(events.get("mcpServers")), [events]);

	return {
		personName: stringSetting(events.get("personName"), ""),
		accent: stringSetting(events.get("accent"), "mint"),
		chapterIdleHours: numberSetting(events.get("chapterIdleHours"), DEFAULT_IDLE_HOURS),
		inboxKeepDays: numberSetting(events.get("inboxKeepDays"), DEFAULT_KEEP_DAYS),
		quietTurnsPerHour: numberSetting(events.get("quietTurnsPerHour"), DEFAULT_QUIET_TURNS),
		archiveAfterDays: numberSetting(events.get("archiveAfterDays"), 0) || null,
		linkPreviews: booleanSetting(events.get("linkPreviews"), true),
		defaultBackendId: stringSetting(events.get("defaultBackendId"), "hotline"),
		defaultModelId: optionalStringSetting(events.get("defaultModelId")),
		lastModelId: optionalStringSetting(events.get("lastModelId")),
		mcpServers,
		enabledModels,
		computerRuntime: optionalStringSetting(events.get("computerRuntime")),
		computerImage: optionalStringSetting(events.get("computerImage")),
		skillsHome: optionalStringSetting(events.get("skillsHome")),
	};
}

/**
 * One setting as the owner last wrote it, undefined when they never did or
 * have cleared it. For a setting whose whole object a write replaces, so the
 * writer can change one key and keep the rest.
 */
export function useRawSetting(key: string): unknown {
	const events = useRoom(pickSettings);
	const event = events.get(key);
	return event === undefined || event.deleted ? undefined : event.value;
}

/**
 * A number that goes up whenever the room's model choices may have changed:
 * a connection added or removed, a provider's list refreshed or edited, or
 * the "Models shown" filter saved. A list fetched in an effect that depends
 * on it is fetched again, so no picker waits for a restart.
 */
export function useModelsRevision(): number {
	return useRoom(pickModelsRevision);
}

function changesModels(item: RoomItem): boolean {
	return (
		item.kind === "credential" ||
		item.kind === "models" ||
		(item.kind === "setting" && item.id === "enabledModels")
	);
}

/**
 * The jobs still waiting to fire, soonest first. Folded from the room the
 * same way settings are, so the header pill and the teammate list see one
 * picture.
 */
export function useRoomJobs(): ScheduledJob[] {
	return useRoom(pickJobs);
}

const pickArchived = (state: RoomState) => state.archived;
/**
 * The archived teammates of the desk on screen, the one archived last first.
 * They are records on the room stream and on no roster, so the window reads
 * them from the fold it already keeps.
 */
export function useArchivedTeammates(): ArchivedTeammate[] {
	return useRoom(pickArchived);
}

const NONE_ARCHIVED: ArchivedTeammate[] = [];

/** A teammate's record while it is archived, or null for one on the team or removed. */
function archivedFrom(item: RoomItem): ArchivedTeammate | null {
	if (item.kind !== "persona" || item.deleted || typeof item.archivedAt !== "number") return null;
	if (typeof item.id !== "string" || item.id === "" || typeof item.name !== "string") return null;
	return { persona: item as unknown as Persona, archivedAt: item.archivedAt };
}

function takeArchived(items: RoomItem[]): ArchivedTeammate[] {
	const latest = takeKind(items, "persona");
	const archived = [...latest.values()].flatMap((item) => archivedFrom(item) ?? []);
	return archived.length === 0 ? NONE_ARCHIVED : sortArchived(archived);
}

function sortArchived(archived: ArchivedTeammate[]): ArchivedTeammate[] {
	return archived.sort((a, b) => b.archivedAt - a.archivedAt || a.persona.name.localeCompare(b.persona.name));
}

/**
 * How long ago a teammate was archived, in the largest unit that still
 * reads: "today", "yesterday", "3 days ago", "3 weeks ago", "2 months ago".
 */
export function archivedAgo(at: number, now = Date.now()): string {
	const days = Math.floor(Math.max(0, now - at) / 86_400_000);
	if (days < 1) return "today";
	if (days < 2) return "yesterday";
	if (days < 14) return `${days} days ago`;
	if (days < 60) return `${Math.floor(days / 7)} weeks ago`;
	if (days < 365) return `${Math.floor(days / 30)} months ago`;
	return days < 730 ? "a year ago" : `${Math.floor(days / 365)} years ago`;
}

/** A linked desk's ask to turn a desk's side of "Allow cross-desk communications" on: the desk whose card it is, the asking desk, its name there, and when it asked. */
export type LinkAsk = { deskId: string; fromKey: string; wire?: ReturnType<typeof wireFor>; from: string; name: string; ts: number; key: string };

/** The asks a desk's links hold, oldest first: each is that desk's own card, never a teammate's. */
export function linkAsksOf(deskId: string, links: ReadonlyMap<string, RoomItem>): LinkAsk[] {
	const records = [...links.values()].flatMap((link) =>
		link.deleted || typeof link.deskId !== "string" ? [] : [{ deskId: link.deskId, key: link.key, name: link.name ?? link.deskId, called: link.called, askedAt: link.askedAt }],
	);
	const names = linkNamesFrom(records);
	const asks: LinkAsk[] = [];
	for (const link of records) {
		if (!link.key || typeof link.askedAt !== "number") continue;
		const name = names.get(link.deskId) ?? link.name;
		asks.push({ deskId, from: link.deskId, fromKey: link.key, name, ts: link.askedAt, key: `${deskId}\u0000link-ask:${link.deskId}:${link.key}:${link.askedAt}` });
	}
	return asks.sort((a, b) => a.ts - b.ts);
}

const NO_ASKS: LinkAsk[] = [];

/**
 * The asks from linked desks waiting on the person, on each of `deskIds`
 * (the desks this window holds a desk or owner seat on), kept as each
 * desk's room moves: a push, never a poll.
 */
export function useLinkAsks(deskIds: readonly string[]): LinkAsk[] {
	const wanted = [...new Set(deskIds)].sort().join("\n");
	const [asks, setAsks] = useState<LinkAsk[]>(NO_ASKS);
	useEffect(() => {
		if (wanted === "") {
			setAsks(NO_ASKS);
			return;
		}
		const rooms = wanted.split("\n").map((deskId) => ({ deskId, wire: wireFor(deskId), room: roomFor(deskId) }));
		const read = () => {
			const next = rooms.flatMap(({ deskId, room, wire }) => linkAsksOf(deskId, room.snapshot().links).map((ask) => ({ ...ask, wire }))).sort((a, b) => a.ts - b.ts);
			setAsks((known) => (known.length === next.length && known.every((one, at) => one.wire === next[at]?.wire && one.key === next[at]?.key && one.name === next[at]?.name) ? known : next.length === 0 ? NO_ASKS : next));
		};
		const stops = rooms.map(({ room }) => room.subscribe(read));
		read();
		return () => {
			for (const stop of stops) stop();
		};
	}, [wanted]);
	return asks.every((ask) => deskIds.includes(ask.deskId)) ? asks : NO_ASKS;
}

/** How far away a fire is, in the smallest unit that still reads. */
export function nextText(at: number, now = Date.now()): string {
	const delta = at - now;
	if (delta <= 0) return "now";
	if (delta < 60_000) return `in ${Math.max(1, Math.round(delta / 1_000))}s`;
	if (delta < 3_600_000) return `in ${Math.round(delta / 60_000)}m`;
	if (delta < 86_400_000) return `in ${Math.round(delta / 3_600_000)}h`;
	return `in ${Math.round(delta / 86_400_000)}d`;
}

/**
 * What the conversation's Schedules key says after its count: when the
 * soonest job runs next ("Next in 2h"); whom the jobs wait on when every job
 * that runs is waiting on a colleague's reply, with no run to come ("Waiting
 * on Huck"); or Paused while background work is off and only the
 * teammate's own jobs remain.
 */
export function scheduleSummary(jobs: readonly ScheduledJob[], backgroundWork: boolean, nameOf: (personaId: string) => string, now = Date.now()): string {
	const running = jobs.filter((job) => !job.pausedOnMove && job.dispatching === undefined && (job.operatorCreated || backgroundWork));
	const next = running
		.filter((job) => job.awaiting === undefined)
		.reduce<ScheduledJob | null>((soonest, job) => (soonest === null || job.nextAt < soonest.nextAt ? job : soonest), null);
	if (next !== null) return `Next ${nextText(next.nextAt, now)}`;
	const waiting = [...new Set(running.flatMap((job) => job.awaiting ?? []))];
	return waiting.length > 0 ? `Waiting on ${waiting.map(nameOf).join(", ")}` : "Paused";
}

/** An interval as a person would say it. */
export function durationText(ms: number): string {
	if (ms < 60_000) return `${Math.round(ms / 1_000)}s`;
	if (ms < 3_600_000) return `${Math.round(ms / 60_000)}m`;
	if (ms < 86_400_000) return `${Math.round(ms / 3_600_000)}h`;
	return `${Math.round(ms / 86_400_000)}d`;
}

/** The prompt's first line, which is what the list has room to show. */
export function firstLine(prompt: string): string {
	const line = prompt.split(/\r?\n/, 1)[0] ?? "";
	return line.trim() === "" ? prompt.trim() : line;
}

function takeJobs(items: RoomItem[]): ScheduledJob[] {
	const jobs: ScheduledJob[] = [];
	for (const item of items) {
		const job = jobFromEvent(item);
		if (job) jobs.push(job);
	}
	return sortJobs(jobs);
}

/**
 * The event's `kind` is always `schedule`. A loop is the job that carries
 * `every`, a calendar loop included, which carries a day there beside its
 * `calendar`; a one-shot is everything else that still reads as a job. A
 * half-written line is skipped, the same as a teammate that does not read
 * as a persona, and so is a job that has ended: it fires no more.
 */
function jobFromEvent(item: RoomItem): ScheduledJob | null {
	if (item.kind !== "schedule" || item.deleted || item.endedAt !== undefined) return null;
	if (typeof item.id !== "string" || item.id === "") return null;
	if (typeof item.personaId !== "string" || item.personaId === "") return null;
	if (typeof item.prompt !== "string" || item.prompt.trim() === "") return null;
	if (typeof item.nextAt !== "number" || typeof item.createdAt !== "number") return null;
	const every = typeof item.every === "number" ? item.every : undefined;
	const when = typeof item.when === "number" ? item.when : undefined;
	const calendar = every !== undefined ? calendarFrom(item.calendar) : null;
	const awaiting = stringList(item.awaiting);
	return {
		id: item.id,
		personaId: item.personaId,
		kind: every !== undefined ? "loop" : "schedule",
		...(when !== undefined ? { when } : {}),
		...(every !== undefined ? { every } : {}),
		...(calendar !== null ? { calendar } : {}),
		prompt: item.prompt,
		...(item.quiet === true ? { quiet: true } : {}),
		operatorCreated: item.operatorCreated === true,
		...(item.pausedOnMove === true ? { pausedOnMove: true } : {}),
		...(typeof item.dispatching === "number" ? { dispatching: item.dispatching } : {}),
		nextAt: item.nextAt,
		createdAt: item.createdAt,
		...(awaiting !== null ? { awaiting } : {}),
		...(typeof item.fromItem === "string" && item.fromItem !== "" ? { fromItem: item.fromItem } : {}),
	};
}

/** A list of ids as the core writes one, or null for anything else. */
function stringList(value: unknown): string[] | null {
	return Array.isArray(value) && value.length > 0 && value.every((one) => typeof one === "string") ? value : null;
}

const CALENDAR_DAYS: readonly CalendarDay[] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/** A calendar as the core writes it, or null for one this window cannot read: its loop is then read by its `every`. */
function calendarFrom(value: unknown): Calendar | null {
	if (typeof value !== "object" || value === null) return null;
	const { at, days } = value as { at?: unknown; days?: unknown };
	if (typeof at !== "string" || !/^\d{2}:\d{2}$/.test(at)) return null;
	if (!Array.isArray(days) || days.length === 0) return null;
	if (!days.every((day): day is CalendarDay => CALENDAR_DAYS.includes(day as CalendarDay))) return null;
	return { at, days };
}

function sortJobs(jobs: ScheduledJob[]): ScheduledJob[] {
	return jobs.slice().sort((a, b) => a.nextAt - b.nextAt || a.id.localeCompare(b.id));
}

function takeKind(items: RoomItem[], kind: string): Map<string, RoomItem> {
	const map = new Map<string, RoomItem>();
	for (const item of items) {
		if (item.kind === kind && typeof item.id === "string") map.set(item.id, item);
	}
	return map;
}

function listSetting(event: RoomItem | undefined): McpServer[] {
	if (!event || event.deleted) return [];
	return mcpServersFrom(event.value);
}

function numberSetting(event: RoomItem | undefined, fallback: number): number {
	if (!event || event.deleted || typeof event.value !== "number") return fallback;
	return event.value;
}

function booleanSetting(event: RoomItem | undefined, fallback: boolean): boolean {
	if (!event || event.deleted || typeof event.value !== "boolean") return fallback;
	return event.value;
}

function stringSetting(event: RoomItem | undefined, fallback: string): string {
	if (!event || event.deleted || typeof event.value !== "string") return fallback;
	return event.value;
}

function optionalStringSetting(event: RoomItem | undefined): string | null {
	if (!event || event.deleted || typeof event.value !== "string") return null;
	return event.value;
}

/**
 * A provider absent from the object shows every model. A value that is not
 * an object, or an entry that is not an array of strings, reads as absent —
 * the same rule the core uses, so a bad setting costs its own filter.
 */
function enabledModelsSetting(event: RoomItem | undefined): Record<string, string[]> {
	if (!event || event.deleted || event.value === null || typeof event.value !== "object" || Array.isArray(event.value)) {
		return {};
	}
	const out: Record<string, string[]> = {};
	for (const [provider, value] of Object.entries(event.value as Record<string, unknown>)) {
		if (!Array.isArray(value) || value.some((item) => typeof item !== "string")) continue;
		out[provider] = value;
	}
	return out;
}
