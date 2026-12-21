import { type ReactNode, useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { putBackIfRefused, useCommitOnLeave } from "../../commitOnLeave";
import { LOCAL_DESK, useActiveDesk, useDesks, wireFor } from "../../desks";
import type { SpaceSetting } from "../../generated/contract";
import { DEFAULT_IDLE_HOURS, DEFAULT_KEEP_DAYS, DEFAULT_QUIET_TURNS } from "../../room";
import { useActiveSpace } from "../../spaces";
import { Picker } from "../../ui/Menu";
import { refused, type Refused } from "../../ui/Refusal";
import { type Accent, ACCENTS, accentOf } from "../../accent";
import { Swatches } from "../../ui/Swatches";
import { Group } from "./Group";
import { SettingsPage } from "./Page";
import { NumberField, Row } from "./Rows";

const MIN_IDLE_HOURS = 1;
const MAX_IDLE_HOURS = 336;
/** The days a closed message between teammates is kept: the desk takes 1 to 3650 (`inboxKeepDays`). */
const MIN_KEEP_DAYS = 1;
const MAX_KEEP_DAYS = 3650;
/** The quiet turns a teammate may begin in an hour before it is paused: the desk takes 1 to 1000 (`quietTurnsPerHour`). */
const MIN_QUIET_TURNS = 1;
const MAX_QUIET_TURNS = 1000;
/** How long a teammate may go with no activity before the desk archives it (`archiveAfterDays`); never unless chosen. */
const ARCHIVE_AFTER = [
	{ id: "", name: "Never" },
	{ id: "14", name: "2 weeks" },
	{ id: "30", name: "1 month" },
	{ id: "90", name: "3 months" },
];

/**
 * What General sets, each a setting the Space keeps (`SpaceSetting`; the
 * Space's name is set on the Space page), with the words said when a desk
 * refuses it. Checked against the contract's list, so a key the Space
 * gains or loses is a type error here.
 */
const GENERAL_KEYS = {
	personName: "Couldn't save your name",
	accent: "Couldn't change the accent",
	chapterIdleHours: "Couldn't save chapter hours",
	inboxKeepDays: "Couldn't save the days",
	quietTurnsPerHour: "Couldn't save the pause",
	archiveAfterDays: "Couldn't change when teammates are archived",
} satisfies Record<Exclude<SpaceSetting, "name">, string>;

export type GeneralKey = keyof typeof GENERAL_KEYS;

/**
 * The sentences a desk refuses a Space's setting with as a rule, written to
 * be read as they are. The refusal carries no code to tell a rule from a
 * failure, so they are matched by their words; any other reads as ours.
 */
const SPACE_REFUSALS: ReadonlySet<string> = new Set([
	"Change this on a desktop.",
	"Change this from a desktop of the Space or from your own phone.",
	"Wait a moment, then try again.",
	"This desk cannot change this Space.",
	"This Space is full. Remove a desk or a device first.",
]);

/** A refusal of one of General's settings: the desk's own words when they are the Space's, otherwise ours. */
export function generalRefused(key: GeneralKey, error: unknown): Refused {
	const said = error instanceof Error ? error.message : String(error);
	return SPACE_REFUSALS.has(said) ? { message: said } : refused(GENERAL_KEYS[key], error);
}

const CAN = "spaceSettings";

/**
 * The desk General reads and writes, and whether a write there changes
 * the whole Space: this computer's desk when it is in the Space on show
 * and its hello says it keeps the Space's settings, so the page holds
 * still while the desk box changes; otherwise the chosen desk, Space-wide
 * only when its own hello says so. A desk in no Space keeps them as its
 * own. `deskId` is undefined with no desk open.
 */
export function useGeneralDesk(): { deskId: string | undefined; space: boolean } {
	const here = useActiveDesk();
	const local = useDesks().some((desk) => desk.id === LOCAL_DESK);
	const space = useActiveSpace();
	const localInSpace = local && space !== undefined && !space.ungrouped && space.deskIds.includes(LOCAL_DESK);
	const ids = [...new Set([...(localInSpace ? [LOCAL_DESK] : []), ...(here ? [here.id] : [])])].join("\n");
	// A hello's grants change only as its connection does.
	const watch = useCallback(
		(changed: () => void) => {
			const stops = ids === "" ? [] : ids.split("\n").map((id) => wireFor(id).onConnection(changed));
			return () => {
				for (const stop of stops) stop();
			};
		},
		[ids],
	);
	const which = useSyncExternalStore(
		watch,
		() => (localInSpace && wireFor(LOCAL_DESK).can(CAN) ? "local" : here !== null && wireFor(here.id).can(CAN) ? "chosen space" : "chosen"),
	);
	if (which === "local") return { deskId: LOCAL_DESK, space: true };
	return { deskId: here?.id, space: which === "chosen space" };
}

/**
 * General: you and the rules conversations follow. Where its desk keeps
 * the Space's settings it is the Space's page, said once at its head
 * ("Kept in" the Space), so nobody changes how long closed messages are
 * kept without seeing it holds for every desk; otherwise it is the desk's,
 * named as every desk's page is. New teammates are on the desk's
 * Providers page, link previews on its Tools page; the theme and the
 * shortcuts are this computer's, on Appearance and the dock's Keyboard
 * shortcuts.
 */
export function GeneralSection({
	personName,
	onPersonName,
	accent,
	onAccent,
	idleHours,
	onIdleHours,
	keepDays,
	onKeepDays,
	quietTurns,
	onQuietTurns,
	archiveAfterDays,
	onArchiveAfter,
	scope,
	inSpace = false,
	onBack,
	refusal,
}: {
	personName: string;
	/** Each change answers whether the desk took it, so a typed field can put back what the room still has. */
	onPersonName(name: string): Promise<boolean>;
	accent: string;
	onAccent(accent: Accent): void;
	idleHours: number;
	onIdleHours(hours: number): Promise<boolean>;
	keepDays: number;
	onKeepDays(days: number): Promise<boolean>;
	quietTurns: number;
	onQuietTurns(turns: number): Promise<boolean>;
	/** Days with no activity after which the desk archives a teammate; null is never. */
	archiveAfterDays: number | null;
	onArchiveAfter(days: number | null): void;
	/** Where the page's settings are kept: the Space's name, or the desk's with more than one desk in the window. */
	scope?: string | undefined;
	/** `scope` is the Space, and every change here reaches each of its desks. */
	inSpace?: boolean;
	onBack?: (() => void) | undefined;
	/** What the desk refused of the last change, under the page. */
	refusal?: ReactNode;
}) {
	// What the room holds now, for a refusal that lands after later renders.
	const room = useRef({ personName, idleHours, keepDays, quietTurns });
	room.current = { personName, idleHours, keepDays, quietTurns };
	const [name, setName] = useState(personName);
	useEffect(() => setName(personName), [personName]);
	const commitName = () => {
		const next = name.trim();
		setName(next);
		if (next !== personName) putBackIfRefused(onPersonName(next), setName, next, () => room.current.personName);
	};
	useCommitOnLeave(commitName);
	const [hours, setHours] = useState(String(idleHours));
	useEffect(() => setHours(String(idleHours)), [idleHours]);
	const commitHours = (raw: string) => {
		setHours(raw);
		const next = Number(raw);
		if (!Number.isInteger(next) || next < MIN_IDLE_HOURS || next > MAX_IDLE_HOURS) return;
		if (next !== idleHours) putBackIfRefused(onIdleHours(next), setHours, raw, () => String(room.current.idleHours));
	};
	const [days, setDays] = useState(String(keepDays));
	useEffect(() => setDays(String(keepDays)), [keepDays]);
	const commitDays = (raw: string) => {
		setDays(raw);
		const next = Number(raw);
		if (!Number.isInteger(next) || next < MIN_KEEP_DAYS || next > MAX_KEEP_DAYS) return;
		if (next !== keepDays) putBackIfRefused(onKeepDays(next), setDays, raw, () => String(room.current.keepDays));
	};
	const [turns, setTurns] = useState(String(quietTurns));
	useEffect(() => setTurns(String(quietTurns)), [quietTurns]);
	const commitTurns = (raw: string) => {
		setTurns(raw);
		const next = Number(raw);
		if (!Number.isInteger(next) || next < MIN_QUIET_TURNS || next > MAX_QUIET_TURNS) return;
		if (next !== quietTurns) putBackIfRefused(onQuietTurns(next), setTurns, raw, () => String(room.current.quietTurns));
	};

	return (
		<SettingsPage title="General" scope={scope} inSpace={inSpace} onBack={onBack}>
			<Group title="You">
				<Row title="Your name" htmlFor="setting-person-name">
					<input
						id="setting-person-name"
						className="field set-inline-field"
						autoComplete="given-name"
						maxLength={100}
						placeholder="Your name"
						value={name}
						onChange={(event) => setName(event.target.value)}
						onBlur={commitName}
						onKeyDown={(event) => {
							if (event.key === "Enter") event.currentTarget.blur();
						}}
					/>
				</Row>
				<Row title="Accent">
					<Swatches value={accentOf(accent)} choices={ACCENTS} label="Accent" attribute="data-accent" onChange={onAccent} />
				</Row>
			</Group>
			<Group title="Conversations">
				<Row title="New chapter after" detail="Hours of quiet" htmlFor="setting-idle">
					<NumberField id="setting-idle" value={hours} min={MIN_IDLE_HOURS} max={MAX_IDLE_HOURS} placeholder={String(DEFAULT_IDLE_HOURS)} onChange={commitHours} />
				</Row>
				{/* A message between teammates that has closed is removed this many days after it closed. */}
				<Row title="Keep closed messages" detail="Days after they close" htmlFor="setting-keep-days">
					<NumberField id="setting-keep-days" value={days} min={MIN_KEEP_DAYS} max={MAX_KEEP_DAYS} placeholder={String(DEFAULT_KEEP_DAYS)} onChange={commitDays} />
				</Row>
				{/* A teammate that begins this many quiet turns in an hour is paused with a card: to the person, times it works without them. */}
				<Row title="Pause a teammate after" detail="Turns an hour without you" htmlFor="setting-quiet-turns">
					<NumberField id="setting-quiet-turns" value={turns} min={MIN_QUIET_TURNS} max={MAX_QUIET_TURNS} placeholder={String(DEFAULT_QUIET_TURNS)} onChange={commitTurns} />
				</Row>
				{/* The desk archives a teammate nobody has used for this long: never its lead, a pinned one, one with a schedule, one waiting on the person or one at work. */}
				<Row title="Archive a teammate after" detail="Time with no activity">
					<Picker
						updown
						value={archiveAfterDays === null ? "" : String(archiveAfterDays)}
						// A number of days another window chose is shown as it is, beside the usual choices.
						choices={archiveAfterDays === null || ARCHIVE_AFTER.some((one) => one.id === String(archiveAfterDays)) ? ARCHIVE_AFTER : [...ARCHIVE_AFTER, { id: String(archiveAfterDays), name: `${archiveAfterDays} days` }]}
						placeholder="Never"
						label="Archive a teammate after"
						onChange={(id) => onArchiveAfter(id === "" ? null : Number(id))}
					/>
				</Row>
			</Group>
			{refusal}
		</SettingsPage>
	);
}
