import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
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

/** What runs the teammate, as the pill's grown half says it: the agent's mark, then the model and its effort. */
export type PillModel = { mark: string | null; line: string };

/** How long the pointer rests on the pill before it grows, and is away before it shrinks: passing over the top line does not make it flash. */
export const GROW_AFTER = 60;
export const SHRINK_AFTER = 150;

/**
 * Where the grown pill goes: to the right, the name staying under the
 * pointer, when the band has the room before its keys (the menu's key, the
 * window's controls) and the conversation's edge; else moved left by only
 * as much as it lacks, and past that its words shorten. Read off the band
 * as it stands, never a fixed width.
 */
export function growRoom(pill: HTMLElement, wants: number, shifted: number): { more: number; shift: number } {
	const row = pill.closest(".band-row");
	const edge = (zone: Element | null | undefined, side: "left" | "right") => {
		if (zone == null) return side === "right" ? Number.POSITIVE_INFINITY : Number.NEGATIVE_INFINITY;
		const box = zone.getBoundingClientRect();
		const style = window.getComputedStyle(zone);
		// A side's own keys (a thread's verbs) stand at its far end: the room ends where they start.
		const keys = [...zone.children].map((key) => key.getBoundingClientRect()).filter((key) => key.width > 0);
		return side === "right"
			? Math.min(box.right - (Number.parseFloat(style.paddingRight) || 0), ...keys.map((key) => key.left))
			: Math.max(box.left + (Number.parseFloat(style.paddingLeft) || 0), ...keys.map((key) => key.right));
	};
	const zones = row === null ? [] : [...row.children];
	const right = edge(zones.find((zone) => zone.classList.contains("band-zone-right")), "right");
	const left = edge(zones.find((zone) => zone.classList.contains("band-zone-left")), "left");
	const box = pill.getBoundingClientRect();
	// Where it rests, whatever it is moved left by now.
	const restLeft = box.left + shifted;
	const restRight = box.right + shifted;
	const roomRight = Math.max(0, right - restRight);
	if (wants <= roomRight) return { more: wants, shift: 0 };
	const shift = Math.max(0, Math.min(wants - roomRight, restLeft - left));
	return { more: Math.min(wants, roomRight + shift), shift };
}

/**
 * The pill: the teammate's face, blinking while it works, its name or the
 * thread's title, and the line beside it when there is one. A press does what
 * `hint` says; it is a key, never a drag region. Given a `model`, it rests
 * the same and grows (owner's pick, 2026-11-30: A) while the pointer is on
 * it or the keyboard is in it: out to the right, its left edge kept so the
 * name never moves under the pointer, to say the agent's mark and the model
 * with its effort, quieter, a key of its own that opens the Model page. A
 * click does not keep it grown; only the keyboard's focus does. `badge` is
 * the agent's mark on the face's corner (D).
 */
export function NamePill({
	entry,
	title,
	line,
	hint,
	onPress,
	badge,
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
	/** The agent's badge, on the face's corner. */
	badge?: ReactNode;
	/** What runs the teammate, as the menu's Model row says it, shown as the pill grows. */
	model?: PillModel | undefined;
	/** Opens the menu on the Model page. */
	onModel?: (() => void) | undefined;
}) {
	const blinking = entry !== undefined && faceBlinks(entry);
	const working = entry !== undefined && isWorking(entry.session);
	const split = model !== undefined && onModel !== undefined;
	const pill = useRef<HTMLDivElement>(null);
	const [hovered, setHovered] = useState(false);
	const [focused, setFocused] = useState(false);
	const open = hovered || focused;
	const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
	const hover = (on: boolean) => {
		if (timer.current !== null) clearTimeout(timer.current);
		timer.current = setTimeout(() => {
			timer.current = null;
			setHovered(on);
		}, on ? GROW_AFTER : SHRINK_AFTER);
	};
	useEffect(() => () => {
		if (timer.current !== null) clearTimeout(timer.current);
	}, []);
	// How far it grows, and whether it moves left to, read as it opens and whenever its words change.
	const shifted = useRef(0);
	const words = model?.line;
	// biome-ignore lint/correctness/useExhaustiveDependencies: the words change what it grows by.
	useLayoutEffect(() => {
		const element = pill.current;
		if (element === null || !open) return;
		// The half's whole width, its words unshortened, whatever room it was given before.
		const half = element.querySelector<HTMLElement>(".name-pill-model");
		if (half !== null) half.style.maxWidth = "none";
		// Rounded up: a word a fraction of a pixel short would end in an ellipsis.
		const wants = Math.ceil(half?.getBoundingClientRect().width ?? 0);
		if (half !== null) half.style.maxWidth = "";
		const { more, shift } = growRoom(element, wants, shifted.current);
		shifted.current = shift;
		element.style.setProperty("--more", `${more}px`);
		element.style.setProperty("--shift", `${-shift}px`);
	}, [open, words]);
	const label = [title, working ? "working" : "", line?.text ?? ""].filter((part) => part !== "").join(", ");
	const who = (
		<>
			{entry !== undefined && (
				<span className="name-pill-face">
					<Avatar id={entry.persona.id} name={entry.persona.name} size={20} hash={entry.persona.avatar?.hash} shut={entry.persona.avatar?.poses?.shut} blinking={blinking} />
					{badge}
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
		// biome-ignore lint/a11y/noStaticElementInteractions: the pointer only grows and shrinks it; its two halves are the keys, and the keyboard reaches both.
		<div
			ref={pill}
			className="lifted name-pill name-pill-split"
			data-open={open || undefined}
			onPointerEnter={() => hover(true)}
			onPointerLeave={() => hover(false)}
			onFocus={() => {
				// A key a click focuses does not keep the pill grown: only the keyboard's place does.
				if (document.documentElement.dataset["input"] !== "pointer") setFocused(true);
			}}
			onBlur={(event) => {
				if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setFocused(false);
			}}
		>
			<button type="button" className="name-pill-who" aria-label={label} title={hint} onClick={onPress}>
				{who}
			</button>
			<span className="name-pill-more">
				<button type="button" className="name-pill-model" aria-label={`Model, ${model.line}`} title="Model" tabIndex={open ? 0 : -1} onClick={onModel}>
					{model.mark !== null && <Mark id={model.mark} size={14} />}
					<span className="name-pill-model-words">{model.line}</span>
				</button>
			</span>
		</div>
	);
}

/**
 * A thread's pill, as a crumb (owner, 2026-11-30): the teammate's face and
 * name, the way back to the conversation, then the thread's title and where
 * it stands, quieter, on one line, the title giving way first. The face
 * wears the agent's badge, as the conversation's pill's does. Only the
 * teammate takes a press; the rest is words, and drags the window as the
 * band's empty room does.
 */
export function ThreadCrumb({
	entry,
	title,
	standing,
	onBack,
	badge,
}: {
	/** Whose thread it is; a thread drawn with no teammate named has an arrow back instead. */
	entry?: RosterEntry | undefined;
	title: string;
	standing: PillLine;
	onBack(): void;
	/** The agent's badge on the face's corner, as the conversation's pill has it. */
	badge?: ReactNode;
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
							{badge}
							{working && !blinking && <span aria-hidden="true" className="name-pill-beat beat" />}
						</span>
						<span className="name-crumb-name">{entry.persona.name}</span>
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
