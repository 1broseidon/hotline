import { MoveTeammate, type Picked } from "./MoveTeammate";
import { SpaceSwitcher } from "./SpaceSwitcher";
import { type AvatarRead, avatarReadOn } from "../avatars";
import { type ReactNode, type FocusEvent, type MouseEvent, useEffect, useRef, useState } from "react";
import { chordKeys } from "../chords";
import { MAX_PINS, movedTo, nudged, shownTeam, teamOrder, type TeamRow } from "../pins";
import { type DragProps, useRailDrag } from "../railDrag";
import { LeadIcon, PersonPlusIcon } from "../icons";
import { openChatWindow } from "../chatWindow";
import { platform, popupTeammateMenu } from "../native";
import { faceBlinks, shownState } from "../activity";
import { glowOf } from "../bubbles";
import type { ConfigChoice, SessionState } from "../generated/contract";
import type { RosterEntry } from "../wire";
import { Avatar } from "../ui/Avatar";
import { AgentBadge } from "../ui/AgentBadge";
import { ModelWords } from "./Pickers";
import { seenOn } from "../deskWatch";
import { useActiveDesk, useDeskFilter } from "../desks";
import { useSpaceDesks } from "../spaces";
import { deskCalmKey, useCalmAll } from "../calm";
import { deskTagName, useLinkNames } from "../deskLinks";
import { useSaved } from "../useSaved";
import type { ArchivedTeammate } from "../room";
import { ArchivedFold, useArchivedFold } from "./Archived";

/**
 * Each teammate carries a vital sign rather than a status pill: the rail is
 * a roster you watch, so the one moving thing in the whole window is
 * whichever agent is currently working. A teammate at rest has no mark and
 * no label, whether or not a session is up behind them — that is plumbing,
 * and they are there either way.
 */
const VITAL: Record<SessionState, { color: string | null; beating: boolean; label: string }> = {
	idle: { color: null, beating: false, label: "" },
	starting: { color: "var(--warn)", beating: true, label: "Starting" },
	ready: { color: null, beating: false, label: "" },
	thinking: { color: "var(--accent)", beating: true, label: "Working" },
	error: { color: "var(--danger)", beating: false, label: "Error" },
	stopped: { color: null, beating: false, label: "" },
};

export function Rail({
	entries,
	elsewhere = {},
	loaded = true,
	selectedId,
	seen,
	onSelect,
	onEdit,
	onArchive,
	onDelete,
	archived = [],
	archivedOpenId = null,
	onOpenArchived,
	onRestoreArchived,
	onDeleteArchived,
	onPin,
	onArrange,
	onLead,
	onNew,
	width,
	compact = false,
	settings,
	search,
	deskKey,
	deskCard,
	updates,
	models = [],
}: {
	/** Hotline Agent's models, for the model a row names while the pointer is over it. */
	models?: ConfigChoice[];
	/** The teammates of the desk on screen. */
	entries: RosterEntry[];
	/** The teammates of every other desk this window holds, by desk: one rail lists them all (BRO-178). */
	elsewhere?: Record<string, RosterEntry[]>;
	/** Whether the desk's roster has arrived; before it, no teammates is not "no teammates yet". */
	loaded?: boolean;
	selectedId: string | null;
	/** The latest ts the window has already shown for each teammate on the desk on screen. */
	seen: Record<string, number>;
	/** A teammate picked; `deskId` names its desk when that is not the desk on screen. */
	onSelect(personaId: string, deskId?: string): void;
	onEdit(personaId: string, deskId?: string): void;
	/** Off the team and kept whole, until it is restored. */
	onArchive(personaId: string, name: string, deskId?: string): void;
	onDelete(personaId: string, name: string, deskId?: string): void;
	/** The archived teammates of every desk listed, folded at the list's foot. */
	archived?: ArchivedTeammate[];
	/** The archived teammate whose conversation is on screen. */
	archivedOpenId?: string | null;
	/** An archived teammate picked: its conversation opens to read. */
	onOpenArchived?(personaId: string, deskId: string): void;
	/** From an archived row's menu. */
	onRestoreArchived?(personaId: string, name: string, deskId: string): void;
	onDeleteArchived?(personaId: string, name: string, deskId: string): void;
	/** Pin at a slot, or unpin with null. */
	onPin(personaId: string, slot: number | null, deskId?: string): void;
	/** The desk's whole order of the list under the pins, after a move. */
	onArrange(personaIds: string[], deskId?: string): void;
	/** Make the teammate its desk's lead, or with false, leave the desk with none. */
	onLead(personaId: string, lead: boolean, deskId?: string): void;
	/** A new teammate: the list's last row, where the new one will stand. */
	onNew(): void;
	/** The dragged width; none in a narrow window, where the rail is the whole window. */
	width?: number | undefined;
	/** Faces only: each name waits on a hover card. */
	compact?: boolean;
	/** The dock at the rail's foot: Settings, the team's search, and the desk's call key. */
	settings: ReactNode;
	search: ReactNode;
	deskKey: ReactNode;
	/** A call to the desk, as a card that grows up out of the dock. */
	deskCard?: ReactNode;
	/** Updates waiting, just above the dock (RailUpdates.tsx). */
	updates?: ReactNode;
}) {
	const [picked, setPicked] = useState<Picked>();
	const [tip, setTip] = useState<Tip | null>(null);
	/* A pin moves along its desk's pins and a row along its desk's list (railDrag.ts). */
	const list = useRef<HTMLDivElement>(null);
	const dragOf = useRailDrag(list, () => setTip(null));
	const desks = useSpaceDesks();
	const linkNames = useLinkNames();
	const active = useActiveDesk();
	const filter = useDeskFilter();
	const here = active?.id ?? "";
	const archivedShown = archived.filter((one) => filter === null || one.deskId === filter);
	const archivedOpen = archivedShown.find((one) => one.deskId === here && one.persona.id === archivedOpenId) ?? null;
	const [archivedUnfolded, toggleArchived, archivedPressed] = useArchivedFold(archivedShown.length, archivedOpen !== null);
	/* Read calmly (calm.ts): a desk's teammates go grey only once it is away, not a second
	 * after the window woke. Where the window's own desk stands is said once, on the
	 * conversation's name pill (owner, 2026-12-08: "only 1 notice not 3"). */
	const calms = useCalmAll(desks.filter((desk) => desk.kind === "remote").map((desk) => ({ key: deskCalmKey(desk), up: desk.state === "open" })));
	const { pinned, rest } = teamOrder(shownTeam(desks, here, filter, entries, elsewhere));
	/* One list of every computer's teammates, as the phone's is (owner, 2026-12-01). A row says its
	 * computer only when it is not the one on screen: "This computer" on every row said nothing. */
	const deskOf = (row: { deskId: string }) => desks.find((desk) => desk.id === row.deskId);
	// A linked desk goes by the name this desk shows it by, the person's if they gave one.
	const shownDesk = (row: { deskId: string }) => (desks.length > 1 && row.deskId !== here ? deskTagName(deskOf(row), linkNames) : undefined);
	const offline = (row: TeamRow) => {
		const desk = deskOf(row);
		if (desk?.kind !== "remote" || desk.state === undefined || desk.state === "open") return false;
		return desk.state === "revoked" || desk.state === "outdated" || calms[deskCalmKey(desk)] === "away";
	};
	const onDesk = (row: { deskId: string }) => row.deskId === here;
	const moveToDesk = (row: TeamRow) => offline(row) || desks.length < 2 ? undefined : () => {
		const { id, name } = row.entry.persona;
		const all = (onDesk(row) ? entries : elsewhere[row.deskId] ?? []).map((e) => e.persona.id);
		setPicked({ source: row.deskId, id, name, all });
	};
	const unread = (row: TeamRow) =>
		onDesk(row) ? unreadOf(row.entry, selectedId, seen) : unreadOf(row.entry, null, seenOn(row.deskId));
	const elsewhereId = (row: TeamRow) => (onDesk(row) ? undefined : row.deskId);
	// A teammate of another desk has its picture there, not on the desk on screen.
	const pictureRead = (row: { deskId: string }) => (onDesk(row) ? undefined : avatarReadOn(row.deskId));
	/* The only teammate on a desk is its lead, and stays it. */
	const alone = (row: TeamRow) => (onDesk(row) ? entries : (elsewhere[row.deskId] ?? [])).length === 1;
	const key = (row: TeamRow) => `${row.deskId}/${row.entry.persona.id}`;
	const showTip: ShowTip = (row, name = "", line = "", face = null, entry) => {
		if (row === null) {
			setTip(null);
			return;
		}
		const box = row.getBoundingClientRect();
		const current = row.getAttribute("aria-current") === "true";
		setTip({ name, line, face, entry, current, left: box.left, top: box.top, width: box.width, height: box.height });
	};
	const archivedFold =
		loaded && onOpenArchived !== undefined && archivedShown.length > 0 ? (
			<ArchivedFold
				archived={archivedShown}
				open={archivedOpen}
				deskNamed={shownDesk}
				pictureRead={pictureRead}
				unfolded={archivedUnfolded}
				pressed={archivedPressed}
				onToggle={toggleArchived}
				compact={compact}
				face={compact ? FACE : 28}
				onOpen={({ persona, deskId }) => onOpenArchived(persona.id, deskId)}
				onRestore={({ persona, deskId }) => onRestoreArchived?.(persona.id, persona.name, deskId)}
				onDelete={({ persona, deskId }) => onDeleteArchived?.(persona.id, persona.name, deskId)}
				onTip={showTip}
			/>
		) : null;
	return (
		<nav
			aria-label="Team"
			className={`rail flex flex-col ${compact ? "rail-compact" : ""}`}
			style={width !== undefined ? { width } : undefined}
		>
			<SpaceSwitcher compact={compact} />
			{picked && <MoveTeammate picked={picked} close={() => setPicked(undefined)} />}
			{/* Down only: nothing in the list may make it scroll sideways (a busy face's turning ring did, on Windows). */}
			<div ref={list} className="rail-list min-h-0 flex-1 overflow-y-auto overflow-x-hidden px-1 pb-2 pt-1" onScroll={() => setTip(null)}>
				{pinned.length + rest.length === 0 ? (
					compact || !loaded ? null :
					<p className="px-2 py-3 text-sm text-ink-3">
						No teammates yet. Each one keeps its own working directory, its own goal and its
						own conversation.
					</p>
				) : (
					<>
						{pinned.length > 0 && (
							<fieldset className={compact ? "rail-pins rail-pins-stacked" : "rail-pins"} data-count={pinsSize(pinned.length)} aria-label="Pinned">
								{pinned.map((row, index) => {
									const { entry } = row;
									// A pin's slot is on its own desk's row of pins.
									const ownPins = pinned.filter((one) => one.deskId === row.deskId);
									const slot = ownPins.indexOf(row);
									return (
										<PinTile
								models={models}
											key={key(row)}
											entry={entry}
											desk={shownDesk(row)}
											read={pictureRead(row)}
											offline={offline(row)}
											slot={slot}
											count={ownPins.length}
											shortcut={index < 9 ? index + 1 : null}
											active={onDesk(row) && entry.persona.id === selectedId}
											unread={unread(row)}
											drag={dragOf(row.deskId, entry.persona.id, true, slot, (to) => onPin(entry.persona.id, to, elsewhereId(row)))}
											compact={compact}
											size={compact ? FACE : PIN_FACE[pinsSize(pinned.length)]}
											onSelect={() => onSelect(entry.persona.id, elsewhereId(row))}
											onEdit={() => onEdit(entry.persona.id, elsewhereId(row))}
											onWindow={() => void openChatWindow(row.deskId, entry.persona.id, entry.persona.name)}
											onMove={moveToDesk(row)}
									onArchive={() => onArchive(entry.persona.id, entry.persona.name, elsewhereId(row))}
											onDelete={() => onDelete(entry.persona.id, entry.persona.name, elsewhereId(row))}
											alone={alone(row)}
											onLead={() => onLead(entry.persona.id, entry.lead !== true, elsewhereId(row))}
											onPin={(at) => onPin(entry.persona.id, at, elsewhereId(row))}
											onTip={showTip}
										/>
									);
								})}
							</fieldset>
						)}
						{rest.map((row, index) => {
							const { entry } = row;
							const pins = pinned.filter((one) => one.deskId === row.deskId).length;
							// A row's place is on its own desk's list, which the
							// filter shows whole or not at all, so a move rewrites
							// that whole list as it is on screen.
							const ownRows = rest.filter((one) => one.deskId === row.deskId).map((one) => one.entry.persona.id);
							const at = ownRows.indexOf(entry.persona.id);
							const moveTo = (to: number | null) => (to === null ? undefined : () => onArrange(movedTo(ownRows, entry.persona.id, to), elsewhereId(row)));
							return (
								<Row
									key={key(row)}
									models={models}
									entry={entry}
									desk={shownDesk(row)}
									read={pictureRead(row)}
									offline={offline(row)}
									shortcut={pinned.length + index < 9 ? pinned.length + index + 1 : null}
									active={onDesk(row) && entry.persona.id === selectedId}
									unread={unread(row)}
									full={pins >= MAX_PINS}
									onSelect={() => onSelect(entry.persona.id, elsewhereId(row))}
									onEdit={() => onEdit(entry.persona.id, elsewhereId(row))}
									onWindow={() => void openChatWindow(row.deskId, entry.persona.id, entry.persona.name)}
									onMove={moveToDesk(row)}
									onArchive={() => onArchive(entry.persona.id, entry.persona.name, elsewhereId(row))}
									onDelete={() => onDelete(entry.persona.id, entry.persona.name, elsewhereId(row))}
									onPin={() => onPin(entry.persona.id, pins, elsewhereId(row))}
									onUp={moveTo(nudged(at, -1, ownRows.length))}
									onDown={moveTo(nudged(at, 1, ownRows.length))}
									drag={dragOf(row.deskId, entry.persona.id, false, at, (to) => onArrange(movedTo(ownRows, entry.persona.id, to), elsewhereId(row)))}
									alone={alone(row)}
									onLead={() => onLead(entry.persona.id, entry.lead !== true, elsewhereId(row))}
									{...(compact ? { onTip: showTip } : {})}
								/>
							);
						})}
					</>
				)}
				{loaded && (
					<button
						type="button"
						className="rail-row rail-add"
						title={`New teammate (${chordKeys("new-teammate")})`}
						aria-label="New teammate"
						onClick={onNew}
					>
						<span className="rail-add-face" aria-hidden="true">
							<PersonPlusIcon />
						</span>
						{!compact && <span className="min-w-0 flex-1 truncate text-ink-2">Add teammate</span>}
					</button>
				)}
				{/* Open, the archived are the list's last part and scroll with it as one list. */}
				{archivedUnfolded && archivedFold}
			</div>
			{/* Closed, the fold is a row of its own under the list: teammates scroll above it and it covers none. */}
			{!archivedUnfolded && archivedFold !== null && <div className="shrink-0 px-1 pb-2">{archivedFold}</div>}

			{updates}
			{deskCard}
			{/* The dock: Settings in the window's corner, search, and the desk's line. */}
			<footer className={compact ? "rail-dock rail-dock-compact" : "rail-dock"}>
				{settings}
				{search}
				{deskKey}
			</footer>
			{tip !== null && (
				<div
					role="tooltip"
					className="rail-tip"
					data-current={tip.current || undefined}
					style={{ left: tip.left, top: tip.top, height: tip.height, minWidth: tip.width, ["--row" as string]: `${tip.width}px` }}
				>
					<span className="rail-tip-face" style={{ paddingLeft: (tip.width - FACE) / 2 }}>{tip.face}</span>
					<span className="min-w-0">
						<span className="block truncate font-medium text-ink">
							{tip.name}
							{tip.entry !== undefined && <ModelWords entry={tip.entry} models={models} />}
						</span>
						{tip.line !== "" && <span className="block truncate text-sm text-ink-3">{tip.line}</span>}
					</span>
				</div>
			)}
		</nav>
	);
}

function Row({
	entry,
	desk,
	read,
	offline = false,
	shortcut,
	active,
	unread,
	full,
	onSelect,
	onEdit,
	onWindow,
	onMove,
	onArchive,
	onDelete,
	onPin,
	onUp,
	onDown,
	drag,
	alone,
	onLead,
	onTip,
	models,
}: {
	entry: RosterEntry;
	/** Its desk's name, when the rail lists more than one desk. */
	desk?: string | undefined;
	/** Where its picture is read, when that is not the desk on screen. */
	read?: AvatarRead | undefined;
	/** Its desk cannot be reached: the row stays, dimmed, as it last was. */
	offline?: boolean;
	shortcut: number | null;
	active: boolean;
	unread: boolean;
	/** The desk already has its three pins. */
	full: boolean;
	onSelect(): void;
	onEdit(): void;
	/** Opens its chat in a window of its own. */
	onWindow(): void;
	onMove: (() => void) | undefined;
	onArchive(): void;
	onDelete(): void;
	onPin(): void;
	/** One place up or down its desk's list; absent at that end of it. */
	onUp: (() => void) | undefined;
	onDown: (() => void) | undefined;
	/** Dragged along its desk's list to a new place, as a pinned face is along the pins. */
	drag: DragProps;
	/** The only teammate on its desk. */
	alone: boolean;
	onLead(): void;
	/** Faces only: the row shows its name and line on a card while hovered or focused. */
	onTip?: ShowTip;
	models: ConfigChoice[];
}) {
	// While the pointer is over a row of the full rail it says what runs the
	// teammate: its agent's mark on the face's corner and the model beside
	// the name. A teammate of another desk says neither: its models are that desk's.
	const [over, setOver] = useState(false);
	const tells = onTip === undefined && desk === undefined;
	const mine = desk === undefined ? entry : undefined;
	const state = shownState(entry.session);
	const vital = VITAL[state];
	const busy = state === "starting" || entry.drawing;
	const blinking = faceBlinks(entry);
	const line = offline && desk ? `On ${desk}, which is unreachable.` : lineOf(entry);
	const named = desk === undefined ? entry.persona.name : `${entry.persona.name} · ${desk}`;
	const lead = entry.lead === true;
	const face = (
		<span className="relative flex shrink-0">
			<Avatar id={entry.persona.id} name={entry.persona.name} size={onTip === undefined ? 28 : FACE} hash={entry.persona.avatar?.hash} shut={entry.persona.avatar?.poses?.shut} blinking={blinking} busy={busy} read={read} />
			{lead && <LeadBadge />}
			{desk === undefined && <AgentBadge entry={entry} size={onTip === undefined ? 12 : 14} />}
			{onTip !== undefined && unread && <span aria-hidden="true" className="rail-face-unread" />}
			{onTip !== undefined && vital.color !== null && (
				<span
					aria-hidden="true"
					className={`rail-face-vital ${vital.beating && !blinking ? "beat" : ""}`}
					style={{ background: vital.color }}
				/>
			)}
		</span>
	);
	return (
		<button
			type="button"
			data-teammate-row
			data-offline={offline || undefined}
			aria-current={active ? "true" : undefined}
			aria-label={`${named}${lead ? ", team lead" : ""}${vital.label === "" ? "" : `, ${vital.label.toLowerCase()}`}${unread ? ", unread" : ""}${offline ? ", unreachable" : ""}`}
			className="rail-row group relative"
			{...drag}
			onClick={onSelect}
			{...(onTip !== undefined
				? {
						onMouseEnter: (event: MouseEvent<HTMLButtonElement>) => onTip(event.currentTarget, named, line, face, mine),
						onFocus: (event: FocusEvent<HTMLButtonElement>) => onTip(event.currentTarget, named, line, face, mine),
						onMouseLeave: () => onTip(null),
						onBlur: () => onTip(null),
					}
				: { onMouseEnter: () => setOver(true), onMouseLeave: () => setOver(false) })}
			onContextMenu={(event) => {
				event.preventDefault();
				void popupTeammateMenu({
					onOpen: onSelect,
					onWindow,
					onEdit,
					onMove,
					onArchive,
					onDelete,
					pin: { pinned: false, full, onToggle: onPin },
					move: { ...(onUp !== undefined ? { onUp } : {}), ...(onDown !== undefined ? { onDown } : {}) },
					lead: { lead, alone, onToggle: onLead },
				});
			}}
		>
			{unread && onTip === undefined && (
				<span
					aria-hidden="true"
					className="absolute left-[1px] top-1/2 h-1.5 w-1.5 -translate-y-1/2 rounded-full bg-accent"
				/>
			)}
			{face}
			{onTip === undefined && (
			<span className="min-w-0 flex-1">
				<span className="flex h-[18px] items-center gap-1.5">
					<span className={`min-w-0 flex-1 truncate ${unread ? "font-semibold text-ink" : "font-medium text-ink"}`}>
						{entry.persona.name}
						{desk !== undefined && <span className="rail-desk">{desk}</span>}
						{tells && over && <ModelWords entry={entry} models={models} />}
					</span>
					{shortcut !== null && (
						<kbd
							aria-hidden="true"
							className="kbd opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100"
						>
							⌃{shortcut}
						</kbd>
					)}
					{vital.color !== null && (
						<span
							aria-hidden="true"
							className={`h-2 w-2 shrink-0 rounded-full ${vital.beating && !blinking ? "beat" : ""}`}
							style={{ background: vital.color }}
						/>
					)}
				</span>
				<span
					className={`block h-4 truncate text-sm ${unread ? "text-ink-2" : "text-ink-3"}`}
				>
					{line}
				</span>
			</span>
			)}
		</button>
	);
}

/** What a row says under the name: what it is on while it works, the last line, or the goal. */
function lineOf(entry: RosterEntry): string {
	const state = shownState(entry.session);
	const vital = VITAL[state];
	const { preview, activity } = entry;
	if (state === "thinking" && activity !== undefined) return activity;
	return preview
		? `${preview.from === "me" ? "You: " : ""}${oneLine(preview.text)}`
		: vital.label || oneLine(entry.persona.goal);
}

/**
 * How the pins are laid out, as the phone's list lays them (hotline-mobile
 * 7897ec9, cc43fbc; owner, 2026-11-29): one alone, larger and centred; two
 * or three in a row; four or more in rows of three, the last row centred.
 * Every desk's pins are one group.
 */
export function pinsSize(count: number): "one" | "row" | "rows" {
	return count <= 1 ? "one" : count <= 3 ? "row" : "rows";
}
/** The pinned face's size for each layout. */
const PIN_FACE = { one: 72, row: 56, rows: 44 } as const;

/**
 * A pinned teammate: a larger face with the name under it, carrying what its
 * row did — the vital, the unread dot, the busy ring — standing in its own
 * light, the one its conversation has. In the faces-only rail the tiles
 * stack and the name waits on the hover card. Dragged along the row to
 * reorder; the menu's Move left / right does the same for the keyboard.
 */
function PinTile({
	entry,
	desk,
	read,
	offline = false,
	slot,
	count,
	shortcut,
	active,
	unread,
	drag,
	compact,
	size,
	onSelect,
	onEdit,
	onWindow,
	onMove,
	onArchive,
	onDelete,
	onPin,
	alone,
	onLead,
	onTip,
	models,
}: {
	models: ConfigChoice[];
	entry: RosterEntry;
	/** Its desk's name, when the rail lists more than one desk. */
	desk?: string | undefined;
	/** Where its picture is read, when that is not the desk on screen. */
	read?: AvatarRead | undefined;
	offline?: boolean;
	slot: number;
	count: number;
	shortcut: number | null;
	active: boolean;
	unread: boolean;
	drag: DragProps;
	compact: boolean;
	/** The face's size, by how many are pinned. */
	size: number;
	onSelect(): void;
	onEdit(): void;
	/** Opens its chat in a window of its own. */
	onWindow(): void;
	onMove: (() => void) | undefined;
	onArchive(): void;
	onDelete(): void;
	/** Moves it to a slot, or unpins it with null. */
	onPin(slot: number | null): void;
	alone: boolean;
	onLead(): void;
	onTip: ShowTip;
}) {
	const { persona } = entry;
	// As a row does: what runs it, while the pointer is over it.
	const [over, setOver] = useState(false);
	const mine = desk === undefined ? entry : undefined;
	const state = shownState(entry.session);
	const vital = VITAL[state];
	const busy = state === "starting" || entry.drawing;
	const blinking = faceBlinks(entry);
	const line = offline && desk ? `On ${desk}, which is unreachable.` : lineOf(entry);
	const named = desk === undefined ? persona.name : `${persona.name} · ${desk}`;
	const lead = entry.lead === true;
	const face = (
		<span className="relative flex">
			<Avatar id={persona.id} name={persona.name} size={size} hash={persona.avatar?.hash} shut={persona.avatar?.poses?.shut} blinking={blinking} busy={busy} read={read} />
			{lead && <LeadBadge />}
			{desk === undefined && <AgentBadge entry={entry} size={14} />}
			{unread && <span aria-hidden="true" className="rail-face-unread" />}
			{vital.color !== null && (
				<span
					aria-hidden="true"
					className={`rail-face-vital ${vital.beating && !blinking ? "beat" : ""}`}
					style={{ background: vital.color }}
				/>
			)}
		</span>
	);
	const left = nudged(slot, -1, count);
	const right = nudged(slot, 1, count);
	return (
		<button
			type="button"
			data-teammate-row
			data-pin={slot}
			data-glow={glowOf(persona.bubble, persona.id)}
			data-offline={offline || undefined}
			{...drag}
			aria-current={active ? "true" : undefined}
			aria-label={`${named}${lead ? ", team lead" : ""}, pinned${vital.label === "" ? "" : `, ${vital.label.toLowerCase()}`}${unread ? ", unread" : ""}${offline ? ", unreachable" : ""}`}
			title={compact || shortcut === null ? undefined : `${named} (${chordKeys("teammate-seat").replace("1–9", String(shortcut))})`}
			className="rail-pin group"
			onClick={onSelect}
			onMouseEnter={compact ? (event) => onTip(event.currentTarget, named, line, face, mine) : () => setOver(true)}
			onFocus={compact ? (event) => onTip(event.currentTarget, named, line, face, mine) : undefined}
			onMouseLeave={compact ? () => onTip(null) : () => setOver(false)}
			onBlur={compact ? () => onTip(null) : undefined}
			onContextMenu={(event) => {
				event.preventDefault();
				void popupTeammateMenu({
					onOpen: onSelect,
					onWindow,
					onEdit,
					onMove,
					onArchive,
					onDelete,
					pin: {
						pinned: true,
						full: true,
						onToggle: () => onPin(null),
						...(left !== null ? { onLeft: () => onPin(left) } : {}),
						...(right !== null ? { onRight: () => onPin(right) } : {}),
					},
					lead: { lead, alone, onToggle: onLead },
				});
			}}
		>
			{face}
			{!compact && (
				<span className={`rail-pin-name text-sm ${unread ? "font-semibold text-ink" : "font-medium text-ink-2"}`}>
					{persona.name}
					{over && mine !== undefined && <ModelWords entry={mine} models={models} />}
				</span>
			)}
		</button>
	);
}

/** The team lead's star on its face. The row's own name says it to a screen reader. */
function LeadBadge() {
	return (
		<span aria-hidden="true" className="rail-face-lead" title="Team lead">
			<LeadIcon />
		</span>
	);
}

/** The hover card of a row in the faces-only rail, placed beside the row in the window. */
/** Shows a faces-only row's card, or with no row puts it away. */
type ShowTip = (row: HTMLElement | null, name?: string, line?: string, face?: ReactNode, /** The teammate, when the card may say what runs it: one of the desk on screen. */ entry?: RosterEntry) => void;
/** A hovered face in the faces-only rail, grown out to the right over its own row. */
type Tip = { name: string; line: string; face: ReactNode; entry: RosterEntry | undefined; current: boolean; left: number; top: number; width: number; height: number };

/** Off-screen, and the tape has a line newer than the last one this window showed. */
/** Whether a row shows as unread: the badge on the dock counts these (App.tsx). */
export function unreadOf(
	entry: RosterEntry,
	selectedId: string | null,
	seen: Record<string, number>,
): boolean {
	if (entry.persona.id === selectedId) return false;
	const latest = entry.latest;
	if (latest == null) return false;
	const shown = seen[entry.persona.id];
	return shown == null || latest > shown;
}

/**
 * A preview is one line in a narrow rail, whatever shape it was written in.
 * The markdown an agent writes is rendered in the column and stripped here:
 * asterisks and backticks in a two-inch column are noise, not emphasis. A
 * table's rows are not a line at all, so the prose around it is the preview,
 * and a reply that is only a table says so.
 */
export function oneLine(source: string): string {
	const prose = source.replace(/^\s*\|.*$/gm, "");
	if (prose.trim() === "" && source.trim() !== "") return "Table";
	return prose
		.replace(/^\s{0,3}(```|~~~).*$/gm, "")
		.replace(/^\s{0,3}#{1,6}\s+/gm, "")
		.replace(/^\s{0,3}>\s?/gm, "")
		.replace(/^\s*([-*+]|\d{1,9}[.)])\s+/gm, "")
		.replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
		.replace(/[*_~`]/g, "")
		.replace(/\s+/g, " ")
		.trim();
}

/**
 * The rail's width, whether it is down to faces, and whether it is there
 * at all. Dragged at its edge through three stops — names, faces, gone —
 * closed and opened from the titlebar or the chord, and remembered by this
 * window: a list of names wants to be as wide as your longest name, on a
 * smaller screen the faces are enough, and sometimes you want the room.
 * Closing keeps the rest, so it comes back the way you left it.
 */
export type RailSize = { width: number; open: boolean; compact: boolean };

const RAIL_WIDTH = 240;
export const RAIL_MIN = 180;
const RAIL_MAX = 420;
/* On macOS the faces column holds the traffic lights and the rail's key
 * beside them, so it is wider, and its faces grow to fill it. */
export const RAIL_FACES = platform() === "macos" ? 100 : 52;
/** Faces only: the face in the row's padding, in the rail's gutter. */
const FACE = platform() === "macos" ? 48 : 36;
/** Dragged narrower than this, the names give way to faces rather than squeezing. */
const RAIL_TO_FACES = 120;
/** And narrower than this, the faces go too. */
const RAIL_TO_GONE = 32;
const RAIL_STEP = 16;
const RAIL_KEY = "hotline.rail.size";

const clampWidth = (width: number) => Math.round(Math.min(RAIL_MAX, Math.max(RAIL_MIN, width)));

export function useRailSize(): [RailSize, (next: RailSize | ((was: RailSize) => RailSize)) => void] {
	const [size, setSize] = useState<RailSize>(loadRailSize);
	useSaved(size, (kept) => {
		try {
			localStorage.setItem(RAIL_KEY, JSON.stringify(kept));
		} catch {
			// Quota, private mode: the next launch opens at the default.
		}
	});
	return [size, setSize];
}

function loadRailSize(): RailSize {
	try {
		const parsed: unknown = JSON.parse(localStorage.getItem(RAIL_KEY) ?? "null");
		if (typeof parsed === "object" && parsed !== null) {
			const { width, open } = parsed as Partial<RailSize>;
			return {
				width: typeof width === "number" && Number.isFinite(width) ? clampWidth(width) : RAIL_WIDTH,
				open: open !== false,
				compact: (parsed as Partial<RailSize>).compact === true,
			};
		}
	} catch {
		// Unreadable: the default.
	}
	return { width: RAIL_WIDTH, open: true, compact: false };
}

/** Where a drag that has got to `raw` pixels leaves the rail. */
function dragged(raw: number, size: RailSize): RailSize {
	if (raw < RAIL_TO_GONE) return { ...size, open: false };
	if (raw < RAIL_TO_FACES) return { ...size, open: true, compact: true };
	return { width: clampWidth(raw), open: true, compact: false };
}

/** What the rail is showing now, in pixels: 0 closed, the faces, or its width. */
const shown = (size: RailSize) => (!size.open ? 0 : size.compact ? RAIL_FACES : size.width);

/**
 * The rail's edge: the gutter between it and the pane, which you drag. It
 * stays in the window's left gutter while the rail is closed, so the rail
 * can be pulled back out the way it went. A double-click puts it back to
 * the default width with names; on the keyboard the arrows step through
 * widths, faces and gone, and Enter closes or opens it.
 */
export function RailEdge({ size, onSize }: { size: RailSize; onSize(next: RailSize): void }) {
	const [dragging, setDragging] = useState(false);
	const start = useRef({ x: 0, size });
	useEffect(() => {
		if (!dragging) return;
		document.documentElement.setAttribute("data-resizing", "");
		return () => document.documentElement.removeAttribute("data-resizing");
	}, [dragging]);
	return (
		// biome-ignore lint/a11y/useSemanticElements: a handle that takes focus and arrow keys is ARIA's window splitter, which an <hr> cannot be.
		<div
			role="separator"
			aria-orientation="vertical"
			aria-label="Resize the team"
			aria-valuemin={RAIL_MIN}
			aria-valuemax={RAIL_MAX}
			aria-valuenow={shown(size)}
			tabIndex={0}
			title="Drag to resize, or close"
			className="rail-edge"
			data-dragging={dragging || undefined}
			onPointerDown={(event) => {
				if (event.button !== 0) return;
				event.preventDefault();
				event.currentTarget.setPointerCapture(event.pointerId);
				start.current = { x: event.clientX, size };
				setDragging(true);
			}}
			onPointerMove={(event) => {
				if (!dragging) return;
				const began = start.current.size;
				// Measured from where the drag began, and anything it snaps to keeps
				// the width it began with, not one it passed on the way.
				onSize(dragged(shown(began) + event.clientX - start.current.x, began));
			}}
			onPointerUp={() => setDragging(false)}
			onPointerCancel={() => setDragging(false)}
			onDoubleClick={() => onSize({ width: RAIL_WIDTH, open: true, compact: false })}
			onKeyDown={(event) => {
				if (event.key === "ArrowLeft") {
					event.preventDefault();
					if (!size.open) return;
					if (size.compact) onSize({ ...size, open: false });
					else if (size.width - RAIL_STEP < RAIL_MIN) onSize({ ...size, compact: true });
					else onSize({ ...size, width: clampWidth(size.width - RAIL_STEP) });
				} else if (event.key === "ArrowRight") {
					event.preventDefault();
					if (!size.open) onSize({ ...size, open: true, compact: true });
					else if (size.compact) onSize({ ...size, compact: false });
					else onSize({ ...size, width: clampWidth(size.width + RAIL_STEP) });
				} else if (event.key === "Enter") {
					event.preventDefault();
					onSize({ ...size, open: !size.open });
				}
			}}
		/>
	);
}


