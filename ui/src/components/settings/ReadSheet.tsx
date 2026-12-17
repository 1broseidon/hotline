import { type ReactNode, useEffect, useRef, useState } from "react";
import { ChevronRightIcon } from "../../icons";
import { Scroll } from "../../ui/Scroll";
import { Sheet } from "../SheetParts";
import { TextKey } from "./Rows";

/**
 * A list to read, opened from a row of Settings (a desk's Recent activity,
 * the Space's Recent changes): the window's one sheet (SheetParts.tsx), its
 * title and the quiet line under it, the list scrolling between, and Done.
 * Escape, a press on the scrim or Done closes it, and the keyboard goes back
 * to the key that opened it.
 */
export function ReadSheet({ label, lead, onClose, children }: { label: string; lead: ReactNode; onClose(): void; children: ReactNode }) {
	const panel = useRef<HTMLDivElement>(null);
	useEffect(() => {
		const back = document.activeElement as HTMLElement | null;
		panel.current?.focus();
		return () => back?.focus?.();
	}, []);
	return (
		<Sheet panelRef={panel} label={label} lead={lead} className="set-read" onClose={onClose}>
			<Scroll className="wz-others-scroll">
				<div className="wz-others-body set-pane">{children}</div>
			</Scroll>
			<div className="wz-others-foot">
				<TextKey onClick={onClose}>Done</TextKey>
			</div>
		</Sheet>
	);
}

/**
 * One entry of a list in a ReadSheet, on two lines: who and where, quiet,
 * then the thing itself in mono, cut with its whole text on the pointer. How
 * it ended and when stand at the right, one over the other. An entry with
 * more to read opens it in place under it, its chevron turning.
 */
export function SheetEntry({
	first,
	second,
	tip,
	state,
	tone,
	when,
	label,
	more,
	says = "second",
}: {
	first: ReactNode;
	second?: ReactNode;
	/** The second line's whole words, when it is cut. */
	tip?: string | undefined;
	/** How it ended, in a word or two. */
	state?: string | undefined;
	tone?: "warn" | "danger" | undefined;
	when: string;
	/** The open entry's name for a screen reader. */
	label?: string | undefined;
	more?: ReactNode;
	/** Which line is the entry itself, in the full ink: what was done (second), or a change said in a sentence (first). */
	says?: "first" | "second";
}) {
	const [open, setOpen] = useState(false);
	const words = (
		<>
			<span className="set-row-text">
				<span className="set-entry-first">{first}</span>
				{second !== undefined && (
					<span className="set-entry-second" title={tip}>
						{second}
					</span>
				)}
			</span>
			<span className="set-end">
				<span className="set-value set-entry-end">
					{state !== undefined && <span data-tone={tone}>{state}</span>}
					<span className="set-entry-when">{when}</span>
				</span>
				{more !== undefined && <ChevronRightIcon className="set-slot" />}
			</span>
		</>
	);
	if (more === undefined) return <div className="set-row set-entry" data-says={says}>{words}</div>;
	return (
		<>
			<button type="button" className="set-row set-open set-entry" data-says={says} aria-expanded={open} aria-label={label} onClick={() => setOpen((was) => !was)}>
				{words}
			</button>
			{open && <div className="set-ran set-entry-more">{more}</div>}
		</>
	);
}
