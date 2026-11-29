import type { ReactNode } from "react";
import { faceBlinks, isWorking, shownState } from "../activity";
import { ArrowLeftIcon } from "../icons";
import { Avatar } from "../ui/Avatar";
import type { Connection, RosterEntry } from "../wire";

/*
 * The conversation's header as the phone draws it (owner, 2026-11-29: "a
 * pill to match, so cross OS and mobile it all looks alike"): a pill centred
 * over the conversation with the
 * teammate's face and name, and under the name only what the person must not
 * miss; the menu's count key at the right and, in a thread, a back key at the
 * left, all floating over what scrolls beneath, in the phone's shape on every
 * platform alike.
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
export function conversationLine(connection: Connection, entry: RosterEntry): PillLine {
	if (connection === "connecting") return { text: "Connecting…" };
	if (connection === "closed") return { text: "Reconnecting…" };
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
	expanded,
	onPress,
}: {
	/** Whose face it shows; a thread drawn on its own, with no teammate named, has none. */
	entry?: RosterEntry | undefined;
	/** The teammate's name, or the thread's title in a thread. */
	title: string;
	line: PillLine;
	/** Its tooltip, two or three words: what a press does. */
	hint: string;
	/** For a pill that opens and closes the menu: whether it is out. */
	expanded?: boolean | undefined;
	onPress(): void;
}) {
	const blinking = entry !== undefined && faceBlinks(entry);
	const working = entry !== undefined && isWorking(entry.session);
	return (
		<button
			type="button"
			className="lifted name-pill"
			aria-label={[title, working ? "working" : "", line?.text ?? ""].filter((part) => part !== "").join(", ")}
			aria-expanded={expanded}
			title={hint}
			onClick={onPress}
		>
			{entry !== undefined && (
				<span className="name-pill-face">
					<Avatar id={entry.persona.id} name={entry.persona.name} size={28} hash={entry.persona.avatar?.hash} shut={entry.persona.avatar?.poses?.shut} blinking={blinking} />
					{working && !blinking && <span aria-hidden="true" className="name-pill-beat beat" />}
				</span>
			)}
			<span className="name-pill-words">
				<span className="name-pill-title">{title}</span>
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
 * The band's three places: a key at the left (a thread's way back), the pill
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

/** A thread's way back to its conversation: a round key at the band's left, as the phone's. */
export function FloatBack({ onBack }: { onBack(): void }) {
	return (
		<button type="button" className="lifted lifted-key" title="Back" aria-label="Back to the conversation" onClick={onBack}>
			<ArrowLeftIcon />
		</button>
	);
}
