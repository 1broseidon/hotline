import type { WorkMark } from "../activity";
import { ChevronDownIcon } from "../icons";
import { Glyph } from "../ui/Glyph";

/**
 * What a teammate is doing, said in the chat (owner, 2026-12-09: "a rounded
 * pill like the same shape as the name tag … with the dancing mark and
 * status line"): the mark, moving by what it is on, and the line beside it,
 * in the name pill's shape, standing on the bubbles' edge. The conversation
 * keeps it in a row of its own above the message box, held whether or not
 * it shows, so nothing moves when it comes or goes; a thread floats it over
 * its foot. It fades in and out, and the mark is the only thing in it that
 * moves. A press does what `onToggle` says: opens the turn's path, or folds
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
	const says = title ?? (blocked ? (open ? "Hide the steps" : "Show the steps") : open ? "Hide the path" : "Show the path");
	return (
		<div className="status-pill" data-sleeping={sleeping || undefined} data-blocked={blocked || undefined} data-resting={activity.phase === "rest" || undefined}>
			<button type="button" className="status-pill-key" aria-expanded={open} aria-label={activity.word === "" ? says : undefined} title={says} onClick={onToggle}>
				<Glyph phase={activity.phase} />
				{activity.word !== "" && <span className="status-pill-word">{activity.word}</span>}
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
