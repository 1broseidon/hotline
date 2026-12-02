import { chordKeys } from "../chords";
import { ArrowLeftIcon, CloseIcon } from "../icons";
import { drawsFrame } from "../native";

/**
 * A pane's close key. On macOS it is an X, the window's own controls being
 * the traffic lights at the other corner. Where the page draws the window's
 * controls (Windows, Linux) they stand in the same corner as a pane's band,
 * and a pane's X beside the window's own close was two X's side by side, so
 * there it says Close in words.
 */
export function PaneClose({ onClose }: { onClose(): void }) {
	const title = `Close (${chordKeys("close")})`;
	if (drawsFrame()) {
		return (
			<button type="button" className="control btn btn-sm" title={title} onClick={onClose}>
				Close
			</button>
		);
	}
	return (
		<button type="button" className="control btn-icon" title={title} aria-label="Close" onClick={onClose}>
			<CloseIcon />
		</button>
	);
}

/**
 * The way back from a page of the conversation's menu to the menu, at the
 * head of its band, with the page's title beside the arrow as a screen's
 * header has it. A page under another (Settings' Folders) goes back to that
 * one, and says which (`to`).
 */
export function PageBack({ onBack, title, to = "the menu" }: { onBack(): void; title?: string; to?: string }) {
	return (
		<button type="button" className="control menu-back" title="Back" aria-label={`Back to ${to}`} onClick={onBack}>
			<ArrowLeftIcon />
			{title !== undefined && <span className="menu-back-title">{title}</span>}
		</button>
	);
}
