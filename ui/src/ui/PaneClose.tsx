import { chordKeys } from "../chords";
import { ArrowLeftIcon, CloseIcon } from "../icons";

/**
 * A pane's close key: an X in its band's corner, on every platform. Where
 * the page draws the window's own controls they have a row of their own
 * (ui/Titlebar.tsx), so the two closes never stand side by side.
 */
export function PaneClose({ onClose }: { onClose(): void }) {
	return (
		<button type="button" className="control btn-icon" title={`Close (${chordKeys("close")})`} aria-label="Close" onClick={onClose}>
			<CloseIcon />
		</button>
	);
}

/**
 * The way back from a page, at the head of its band: from a page of the
 * conversation's menu to the menu, from a thread in the conversation's place
 * to the conversation (`to`, said beside the arrow, as the phone's header
 * says where Back goes).
 */
export function PageBack({ onBack, to, title }: { onBack(): void; to?: string; title?: string }) {
	return (
		<button type="button" className="control menu-back" title="Back" aria-label={`Back to ${to === undefined ? "the menu" : `the ${to.toLowerCase()}`}`} onClick={onBack}>
			<ArrowLeftIcon />
			{(to ?? title) !== undefined && <span className="menu-back-title">{to ?? title}</span>}
		</button>
	);
}
