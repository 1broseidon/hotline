import { type ReactNode, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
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

/** What runs the teammate, as the grown pill's second line says it: the agent's mark, then the model and its effort. */
export type PillModel = { mark: string | null; line: string };

/**
 * How long the pointer rests on the pill before it grows, and is away before
 * it shrinks: it opens on purpose, never as the pointer passes over the top
 * line (owner, 2026-11-30).
 */
export const GROW_AFTER = 350;
export const SHRINK_AFTER = 150;
/** The grown pill's height: its two lines and the room above and below them. */
export const ISLAND_HEIGHT = 54;
/**
 * The room the grown pill keeps either side of its second line: its round
 * ends, half its height across, take the corners of a line set close to them.
 */
const ISLAND_PAD = 12;
/** How far the grown pill reaches past the face at the least, so its round end clears it. */
const FACE_CLEAR = 8;
/**
 * How the grown pill stands in the band: as wide as its wider line, grown
 * out evenly either side of where it rests so nothing on its first line
 * moves (`grow`, each side), and moved sideways only when one side of the
 * band has not the room before its keys (the menu's key, the window's
 * controls) or the conversation's edge (`shift`), by just what it lacks.
 * Wider than the band's whole room, it takes all of it, centred there, and
 * its second line shortens (`width`). Read off the band as it stands, never
 * a fixed width.
 */
export function growRoom(pill: HTMLElement, wants: number, shifted: number): { grow: number; shift: number; width: number } {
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
	// Where it rests, whatever it is moved by now.
	const restLeft = box.left - shifted;
	const restWidth = box.right - box.left;
	const centre = restLeft + restWidth / 2;
	const room = right - left;
	const width = Math.min(Math.max(restWidth, wants), Math.max(restWidth, room));
	const grow = (width - restWidth) / 2;
	const at = width >= room ? left + room / 2 : Math.min(Math.max(centre, left + width / 2), right - width / 2);
	return { grow, shift: Number.isFinite(at) ? at - centre : 0, width };
}

/**
 * The pill: the teammate's face, blinking while it works, its name or the
 * thread's title, and the line beside it when there is one. A press does what
 * `hint` says; it is a key, never a drag region. Given a `model`, it rests
 * the same and grows (owner, 2026-11-30: as the phone's island) while the
 * pointer is on it or the keyboard is in it: out evenly on both sides and
 * down into a rounded shape of two lines, its first line where it rested,
 * and under it the agent's mark and the model with its effort, quieter, a
 * key of its own that opens the Model page. It lies over the conversation
 * and moves nothing. A click does not keep it grown; only the keyboard's
 * focus does.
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
	/** What runs the teammate, as the menu's Model row says it, on the grown pill's second line. */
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
	// How far it grows and whether it moves: read as it opens, and again
	// whenever the second line's own width changes while it is open (its
	// words, its effort, its mark, a face or picture landing late), off a
	// copy of the line that is never shortened.
	const shifted = useRef(0);
	const opened = useRef(open);
	opened.current = open;
	const measure = useRef<HTMLSpanElement>(null);
	const fit = useCallback(() => {
		const element = pill.current;
		const copy = measure.current;
		if (element === null || copy === null || !opened.current) return;
		// Rounded up: a word a fraction of a pixel short would end in an ellipsis.
		// As wide as the second line and its room, past the face by enough for the round ends, and never narrower than tall: always a capsule.
		const rest = element.getBoundingClientRect().width;
		const wants = Math.max(Math.ceil(copy.getBoundingClientRect().width) + 2 * ISLAND_PAD, rest + 2 * FACE_CLEAR, ISLAND_HEIGHT + 2 * ISLAND_PAD);
		const { grow, shift, width } = growRoom(element, wants, shifted.current);
		shifted.current = shift;
		element.style.setProperty("--grow", `${grow}px`);
		element.style.setProperty("--shift", `${shift}px`);
		element.style.setProperty("--line-room", `${width - 2 * ISLAND_PAD}px`);
	}, []);
	const words = model?.line;
	const mark = model?.mark;
	// biome-ignore lint/correctness/useExhaustiveDependencies: what the second line says changes what it grows to.
	useLayoutEffect(fit, [fit, open, words, mark]);
	// biome-ignore lint/correctness/useExhaustiveDependencies: the copy is there only while the pill has its second line, which `split` says.
	useLayoutEffect(() => {
		const copy = measure.current;
		if (copy === null || typeof ResizeObserver === "undefined") return;
		const sized = new ResizeObserver(() => fit());
		sized.observe(copy);
		void document.fonts?.ready.then(fit);
		return () => sized.disconnect();
	}, [fit, split]);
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
		// biome-ignore lint/a11y/noStaticElementInteractions: the pointer only grows and shrinks it; its two lines are the keys, and the keyboard reaches both.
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
			<button type="button" className="name-pill-model" aria-label={`Model, ${model.line}`} title="Model" tabIndex={open ? 0 : -1} onClick={onModel}>
				{model.mark !== null && <Mark id={model.mark} size={14} />}
				<span className="name-pill-model-words">{model.line}</span>
			</button>
			<span ref={measure} aria-hidden="true" className="name-pill-model name-pill-model-measure">
				{model.mark !== null && <Mark id={model.mark} size={14} />}
				<span className="name-pill-model-words">{model.line}</span>
			</span>
		</div>
	);
}

/**
 * A thread's pill, as a crumb (owner, 2026-11-30): the teammate's face and
 * name, the way back to the conversation, then the thread's title and where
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
	/** Whose thread it is; a thread drawn with no teammate named has an arrow back instead. */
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
				{entry !== undefined ? (
					<>
						<span className="name-pill-face">
							<Avatar id={entry.persona.id} name={entry.persona.name} size={20} hash={entry.persona.avatar?.hash} shut={entry.persona.avatar?.poses?.shut} blinking={blinking} />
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
