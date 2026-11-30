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
 * The way back from a page of the conversation's menu to the menu, at the
 * head of its band, with the page's title beside the arrow as a screen's
 * header has it.
 */
export function PageBack({ onBack, title }: { onBack(): void; title?: string }) {
	return (
		<button type="button" className="control menu-back" title="Back" aria-label="Back to the menu" onClick={onBack}>
			<ArrowLeftIcon />
			{title !== undefined && <span className="menu-back-title">{title}</span>}
		</button>
	);
}
