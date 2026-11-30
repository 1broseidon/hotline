import type { ReactNode } from "react";
import { chordKeys } from "../chords";
import { ArrowLeftIcon } from "../icons";
import { toggleMaximize } from "../native";

/**
 * The strip along the top of a pane: the window's chrome. It drags, a
 * double-click maximises, and the controls sit above the drag region so
 * they still take the click. A `floating` band is the conversation's and a
 * thread's: no bar behind it, its row the three places of `PillRow`, and what
 * scrolls passes under its keys.
 */
export function Band({ children, floating = false }: { children: ReactNode; floating?: boolean }) {
	return (
		<div className={floating ? "band band-float" : "band"}>
			<div data-tauri-drag-region aria-hidden="true" className="band-drag" onDoubleClick={() => void toggleMaximize()} />
			<div className="band-row">{children}</div>
		</div>
	);
}

/** The step back to the rail, at the head of a band in a narrow window. */
export function BackKey({ onBack }: { onBack(): void }) {
	return (
		<button
			type="button"
			className="control btn-icon -ml-1"
			title={`Back (${chordKeys("close")})`}
			aria-label="Back to the team"
			onClick={onBack}
		>
			<ArrowLeftIcon />
		</button>
	);
}
