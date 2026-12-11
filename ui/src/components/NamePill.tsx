import { type ReactNode, useState } from "react";
import { faceBlinks, isWorking, shownState } from "../activity";
import { ArrowLeftIcon } from "../icons";
import { Avatar } from "../ui/Avatar";
import { AgentBadge } from "../ui/AgentBadge";
import type { ConfigChoice } from "../generated/contract";
import { ModelWords } from "./Pickers";
import type { Connection, RosterEntry } from "../wire";
import type { Calm } from "../calm";

/*
 * The conversation's header as the phone draws it (owner, 2026-11-29: "a
 * pill to match, so cross OS and mobile it all looks alike"): a pill centred
 * over the conversation with the teammate's face and name, and under the
 * name only what the person must not miss, a press on it opening the
 * teammate's Settings; in a thread, the same pill as a crumb, the teammate
 * the way back to the conversation (owner, 2026-11-30). The menu's key stands
 * at the right. All of it floats over what scrolls beneath, in the phone's
 * shape on every platform alike.
 */

/** What the pill says under the name, and in what tone: nothing at all while all is well. */
export type PillLine = { text: string; tone?: "needs" | "danger" | undefined } | null;

/**
 * Under a conversation's name, the phone's rule (hotline-mobile freshness.ts
 * conversationLine): the wire when it is not up, else what the rail's vital
 * says of a teammate starting or failed. Working is the face's blink, not a
 * word; a teammate at rest or stopped says nothing, since whether a session
 * is up is plumbing the window never reports.
 */
export function conversationLine(connection: Connection, entry: RosterEntry, calm: Calm, unpaired = false, deskName = "", behind = false): PillLine {
	// The desk's state is read calmly (calm.ts, `windowUp`): a drop or a connect in progress
	// says nothing, reconnecting is the pill's slow amber ring and no words, and only a desk
	// away says so, by the short name the rail calls it when the window knows one (task-608).
	// A desk that no longer pairs with this computer says so at once.
	if (connection === "outdated") return { text: "Needs a newer Hotline", tone: "danger" };
	if (unpaired) return { text: "Unpaired", tone: "danger" };
	// A desk on 0.52 or older, which this window does not open (task-606, version floor).
	if (behind) return { text: deskName === "" ? "Update that desk first" : `Update ${deskName} first`, tone: "needs" };
	if (calm === "away") return { text: deskName === "" ? "Can't reach desk" : `Can't reach ${deskName}`, tone: "needs" };
	const state = shownState(entry.session);
	if (state === "starting") return { text: "Starting…" };
	if (state === "error") return { text: "Error", tone: "danger" };
	return null;
}

/**
 * The pill: the teammate's face, blinking while it works, its name or the
 * thread's title, and the line under it when there is one. A press does what
 * `hint` says; it is a key, never a drag region.
 */
export function NamePill({
	entry,
	title,
	line,
	hint,
	onPress,
	models,
	reconnecting = false,
}: {
	/** Whose face it shows; a thread drawn on its own, with no teammate named, has none. */
	entry?: RosterEntry | undefined;
	/** The teammate's name, or the thread's title in a thread. */
	title: string;
	line: PillLine;
	/** Its tooltip, two or three words: what a press does. */
	hint: string;
	onPress(): void;
	/** Hotline Agent's models: given, the pill says what runs the teammate while the pointer is over it. */
	models?: ConfigChoice[] | undefined;
	/** The desk is reconnecting past the grace (calm.ts): a slow amber ring travels the pill's edge, and nothing else changes. */
	reconnecting?: boolean;
}) {
	const blinking = entry !== undefined && faceBlinks(entry);
	const working = entry !== undefined && isWorking(entry.session);
	// As a row of the rail does: the agent's mark on the face and the model beside the name, only while pointed at.
	const [over, setOver] = useState(false);
	const tells = entry !== undefined && models !== undefined;
	return (
		<button
			type="button"
			className="lifted name-pill"
			data-reconnecting={reconnecting || undefined}
			onMouseEnter={tells ? () => setOver(true) : undefined}
			onMouseLeave={tells ? () => setOver(false) : undefined}
			aria-label={[title, working ? "working" : "", reconnecting ? "reconnecting" : "", line?.text ?? ""].filter((part) => part !== "").join(", ")}
			title={hint}
			onClick={onPress}
		>
			{entry !== undefined && (
				<span className="name-pill-face">
					<Avatar id={entry.persona.id} name={entry.persona.name} size={20} hash={entry.persona.avatar?.hash} shut={entry.persona.avatar?.poses?.shut} blinking={blinking} />
					{working && !blinking && <span aria-hidden="true" className="name-pill-beat beat" />}
					{tells && <AgentBadge entry={entry} size={10} />}
				</span>
			)}
			<span className="name-pill-words">
				<span className="name-pill-title">
					{title}
					{tells && over && <ModelWords entry={entry} models={models} />}
				</span>
				{line !== null && (
					<span className="name-pill-line" data-tone={line.tone}>
						{line.text}
					</span>
				)}
			</span>
		</button>
	);
}

/**
 * A thread's pill, as a crumb (owner, 2026-11-30): an arrow, the teammate's
 * face and name, together the way back to the conversation (the arrow says
 * so: a face and a name alone did not read as a key, owner 2026-12-01), then
 * the thread's title and where
 * it stands, quieter, on one line, the title giving way first. Only the
 * teammate takes a press; the rest is words, and drags the window as the
 * band's empty room does.
 */
export function ThreadCrumb({
	entry,
	title,
	standing,
	onBack,
}: {
	/** Whose thread it is; a thread drawn with no teammate named has the arrow back alone. */
	entry?: RosterEntry | undefined;
	title: string;
	standing: PillLine;
	onBack(): void;
}) {
	const blinking = entry !== undefined && faceBlinks(entry);
	const working = entry !== undefined && isWorking(entry.session);
	return (
		<div className="lifted name-pill name-crumb">
			<button type="button" className="name-crumb-back" title="Back to conversation" aria-label="Back to conversation" onClick={onBack}>
				<ArrowLeftIcon className="name-crumb-arrow" />
				{entry !== undefined && (
					<>
						<span className="name-pill-face">
							<Avatar id={entry.persona.id} name={entry.persona.name} size={20} hash={entry.persona.avatar?.hash} shut={entry.persona.avatar?.poses?.shut} blinking={blinking} />
							{working && !blinking && <span aria-hidden="true" className="name-pill-beat beat" />}
						</span>
						<span className="name-crumb-name">{entry.persona.name}</span>
					</>
				)}
			</button>
			<span aria-hidden="true" className="name-crumb-sep">
				›
			</span>
			<span className="name-crumb-title">{title}</span>
			{standing !== null && (
				<span className="name-crumb-standing" data-tone={standing.tone}>
					{standing.text}
				</span>
			)}
		</div>
	);
}

/**
 * The band's three places: a key at the left, the pill
 * centred over the column, and the keys at the right. Both sides keep the same
 * room, so the pill stays centred, and the room the window's own controls
 * take, so it never runs under them: past that it shortens with an ellipsis.
 */
export function PillRow({ left, pill, right }: { left?: ReactNode; pill: ReactNode; right?: ReactNode }) {
	return (
		<>
			<div className="band-zone band-zone-left">{left}</div>
			<div className="band-zone band-zone-pill">{pill}</div>
			<div className="band-zone band-zone-right">{right}</div>
		</>
	);
}
