import { useEffect, useState } from "react";
import { type WorkMark, stockWords } from "../activity";
import { ChevronDownIcon } from "../icons";
import { Glyph } from "../ui/Glyph";

/**
 * What a teammate is doing, said in the chat (owner, 2026-12-09: "a rounded
 * pill like the same shape as the name tag … with the dancing mark and
 * status line"): the mark, moving by what it is on, and the line beside it,
 * in the name pill's shape, standing on the bubbles' edge. The conversation
 * keeps it in a row of its own above the message box (StatusRow); a thread
 * floats it over its foot. It fades in and out, and the mark is the only thing in it that
 * moves. Where the teammate has given no words of its own the mark stands
 * alone: the desk's stock words are its name, not drawn. A press does what `onToggle` says: opens the turn's path, or folds
 * the card that waits on the person. Stop is the message box's; a thread
 * with no box of its own (a run beside the conversation) has it here.
 */
export function StatusPill({
	activity,
	sleeping,
	open,
	title,
	onToggle,
	onStop,
}: WorkMark & {
	/** Whether what a press shows is shown. */
	open: boolean;
	/** The tooltip, what a press does; by default the conversation's: the turn's path, or the card's steps. */
	title?: string | undefined;
	onToggle(): void;
	onStop?: (() => void) | undefined;
}) {
	const blocked = activity.phase === "blocked";
	// The desk's stock words say nothing the mark does not: the mark alone,
	// with the words kept as its name (owner, 2026-12-09).
	const stock = stockWords(activity.word);
	const bare = stock || activity.word === "";
	const says = title ?? (blocked ? (open ? "Hide the steps" : "Show the steps") : open ? "Hide the path" : "Show the path");
	return (
		<div className="status-pill" data-sleeping={sleeping || undefined} data-blocked={blocked || undefined} data-resting={activity.phase === "rest" || undefined}>
			<button type="button" className="status-pill-key" aria-expanded={open} data-bare={bare || undefined} aria-label={activity.word === "" ? says : stock ? activity.word : undefined} title={says} onClick={onToggle}>
				<Glyph phase={activity.phase} />
				{!bare && <span className="status-pill-word">{activity.word}</span>}
				{blocked && <ChevronDownIcon className="status-pill-chevron" />}
			</button>
			{onStop !== undefined && !sleeping && (
				<button type="button" className="status-pill-stop" title="Interrupt (Esc)" onClick={onStop}>
					Stop
				</button>
			)}
		</div>
	);
}

/** How long the row stays open with nothing in it, so a gap between two states never closes and opens it again. */
export const ROW_CLOSE_MS = 300;

type Status = WorkMark & { open: boolean; onToggle(): void };

/**
 * The conversation's row for its status pill, over the message box. At rest
 * it is closed, and the last line stands its usual gap over the box; when a
 * status comes it opens, easing its height while the conversation stays on
 * its last line, so the bubbles rise by the row's height rather than jump
 * (a conversation scrolled up stays where it is read). It stays open while
 * one state hands to the next and its words change, and closes only once
 * nothing has been said for ROW_CLOSE_MS.
 */
export function StatusRow({ status }: { status: Status | undefined }) {
	const on = status !== undefined;
	const [held, setHeld] = useState(on);
	useEffect(() => {
		if (on) {
			setHeld(true);
			return;
		}
		const timer = window.setTimeout(() => setHeld(false), ROW_CLOSE_MS);
		return () => window.clearTimeout(timer);
	}, [on]);
	return (
		<div className="status-row relative shrink-0 px-6" data-open={on || held || undefined}>
			<div className="mx-auto flex w-full max-w-[43rem]">
				{status !== undefined && <StatusPill activity={status.activity} sleeping={status.sleeping} open={status.open} onToggle={status.onToggle} />}
			</div>
		</div>
	);
}
