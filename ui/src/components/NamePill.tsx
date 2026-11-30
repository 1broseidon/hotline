import { type ReactNode, useLayoutEffect, useRef } from "react";
import { faceBlinks, isWorking, shownState } from "../activity";
import { ArrowLeftIcon } from "../icons";
import { Avatar } from "../ui/Avatar";
import { Mark } from "../ui/Mark";
import type { Connection, RosterEntry } from "../wire";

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
export function conversationLine(connection: Connection, entry: RosterEntry): PillLine {
	if (connection === "connecting") return { text: "Connecting…" };
	if (connection === "closed") return { text: "Reconnecting…" };
	const state = shownState(entry.session);
	if (state === "starting") return { text: "Starting…" };
	if (state === "error") return { text: "Error", tone: "danger" };
	return null;
}

/** What runs the teammate, as the pill's second half says it: the agent's mark, then the model and its effort. */
export type PillModel = { mark: string | null; line: string };

/**
 * Whether the pill's model words fit beside the name: they are put back and
 * the pill measured, and where anything in it would shorten they are left
 * out, the mark staying; past that the name shortens. Measured in the room
 * the band gives the pill, never at a fixed width, and done at once, before
 * the frame is drawn.
 */
export function fitPill(pill: HTMLElement): void {
	if (pill.querySelector(".name-pill-model-words") === null) return;
	pill.removeAttribute("data-drop");
	const short = (element: Element | null) => element !== null && element.scrollWidth > element.clientWidth;
	if (short(pill) || short(pill.querySelector(".name-pill-title")) || short(pill.querySelector(".name-pill-model-words"))) pill.setAttribute("data-drop", "");
}

/**
 * The pill: the teammate's face, blinking while it works, its name or the
 * thread's title, and the line beside it when there is one. A press does what
 * `hint` says; it is a key, never a drag region. Given a `model`, the pill
 * has a second half, a key of its own (trial, 2026-11-30: the old bar always
 * said the model): the agent's mark and the model with its effort, quieter,
 * a press on it opening the Model page. The line, when there is one, wins
 * room over the model's words, which go first, then the name shortens.
 */
export function NamePill({
	entry,
	title,
	line,
	hint,
	onPress,
	model,
	onModel,
}: {
	/** Whose face it shows; a thread drawn on its own, with no teammate named, has none. */
	entry?: RosterEntry | undefined;
	/** The teammate's name, or the thread's title in a thread. */
	title: string;
	line: PillLine;
	/** Its tooltip, two or three words: what a press does. */
	hint: string;
	onPress(): void;
	/** What runs the teammate, as the menu's Model row says it. */
	model?: PillModel | undefined;
	/** Opens the menu on the Model page. */
	onModel?: (() => void) | undefined;
}) {
	const blinking = entry !== undefined && faceBlinks(entry);
	const working = entry !== undefined && isWorking(entry.session);
	const split = model !== undefined && onModel !== undefined;
	const pill = useRef<HTMLDivElement>(null);
	useLayoutEffect(() => {
		if (pill.current !== null) fitPill(pill.current);
	});
	// biome-ignore lint/correctness/useExhaustiveDependencies: the pill is only measured while it has its model half, which `split` says.
	useLayoutEffect(() => {
		const element = pill.current;
		const row = element?.closest(".band-row") ?? element?.parentElement;
		if (element == null || row == null) return;
		const fit = () => fitPill(element);
		const sized = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(fit);
		sized?.observe(row);
		// The face it is drawn in may land after it is first measured.
		void document.fonts?.ready.then(fit);
		return () => sized?.disconnect();
	}, [split]);
	const label = [title, working ? "working" : "", line?.text ?? ""].filter((part) => part !== "").join(", ");
	const who = (
		<>
			{entry !== undefined && (
				<span className="name-pill-face">
					<Avatar id={entry.persona.id} name={entry.persona.name} size={20} hash={entry.persona.avatar?.hash} shut={entry.persona.avatar?.poses?.shut} blinking={blinking} />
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
		</>
	);
	if (!split) {
		return (
			<button type="button" className="lifted name-pill" aria-label={label} title={hint} onClick={onPress}>
				{who}
			</button>
		);
	}
	return (
		<div ref={pill} className="lifted name-pill name-pill-split">
			<button type="button" className="name-pill-who" aria-label={label} title={hint} onClick={onPress}>
				{who}
			</button>
			<button type="button" className="name-pill-model" aria-label={`Model, ${model.line}`} title="Model" onClick={onModel}>
				{model.mark !== null && <Mark id={model.mark} size={14} />}
				<span className="name-pill-model-words">{model.line}</span>
			</button>
		</div>
	);
}

/**
 * A thread's pill, as a crumb (owner, 2026-11-30): the teammate's face and
 * name, the way back to the conversation, then the thread's title and where
 * it stands, quieter, on one line, the title giving way first. After the
 * name, the agent's mark alone, as the conversation's pill has it. Only the
 * teammate takes a press; the rest is words, and drags the window as the
 * band's empty room does.
 */
export function ThreadCrumb({
	entry,
	title,
	standing,
	onBack,
	mark,
}: {
	/** Whose thread it is; a thread drawn with no teammate named has an arrow back instead. */
	entry?: RosterEntry | undefined;
	title: string;
	standing: PillLine;
	onBack(): void;
	/** The agent's mark after the name, as the conversation's pill draws it; no model words here. */
	mark?: string | null | undefined;
}) {
	const blinking = entry !== undefined && faceBlinks(entry);
	const working = entry !== undefined && isWorking(entry.session);
	return (
		<div className="lifted name-pill name-crumb">
			<button type="button" className="name-crumb-back" title="Back to conversation" aria-label="Back to conversation" onClick={onBack}>
				{entry !== undefined ? (
					<>
						<span className="name-pill-face">
							<Avatar id={entry.persona.id} name={entry.persona.name} size={20} hash={entry.persona.avatar?.hash} shut={entry.persona.avatar?.poses?.shut} blinking={blinking} />
							{working && !blinking && <span aria-hidden="true" className="name-pill-beat beat" />}
						</span>
						<span className="name-crumb-name">{entry.persona.name}</span>
						{mark != null && <Mark id={mark} size={14} />}
					</>
				) : (
					<ArrowLeftIcon />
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
