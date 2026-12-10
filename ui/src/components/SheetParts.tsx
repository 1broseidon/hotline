import { type KeyboardEvent, useId, useRef, useState } from "react";
import { InfoIcon } from "../icons";

/*
 * What the Other agents sheets share: the setup wizard's list of names
 * (Welcome.tsx OthersSheet) and the new teammate's picker of one
 * (TeammatePickers.tsx OtherAgentsPicker). Both are drawn on `.wz-others`.
 */

/** What the (i) beside an agent that runs the person's own install says when it is absent. */
export const NOT_INSTALLED = "Not installed. Install it yourself.";

/** What Tab may land on inside a sheet. */
const STOPS = 'button:not(:disabled), [href], input:not(:disabled), [tabindex]:not([tabindex="-1"])';

/**
 * A sheet's keys: Escape closes; Tab goes round inside. Keys from a sheet
 * opened over this one (a terminal sign-in) pass through React's tree but
 * are its own.
 */
export function sheetKeys(event: KeyboardEvent<HTMLElement>, onClose: () => void): void {
	const sheet = event.currentTarget;
	if (!sheet.contains(event.target as Node)) return;
	if (event.key === "Escape") {
		event.stopPropagation();
		onClose();
		return;
	}
	if (event.key !== "Tab") return;
	const stops = [...sheet.querySelectorAll<HTMLElement>(STOPS)];
	const first = stops[0];
	const last = stops.at(-1);
	if (first === undefined || last === undefined) return;
	const at = document.activeElement;
	if (event.shiftKey && (at === first || at === sheet)) {
		event.preventDefault();
		last.focus();
	} else if (!event.shiftKey && at === last) {
		event.preventDefault();
		first.focus();
	}
}

/**
 * A small (i) beside a name whose one sentence shows in the window's own tip
 * (`.tip`) while the pointer or the keyboard is on it, beneath it, or above
 * when there is no room, and never past the sheet's sides. The sentence is the key's accessible description,
 * so it is read without the tip; a press shows it too, for a hand with no
 * pointer to rest.
 */
export function InfoTip({ name, about }: { name: string; about: string }) {
	const id = useId();
	const key = useRef<HTMLButtonElement>(null);
	const tip = useRef<HTMLSpanElement>(null);
	const [at, setAt] = useState<{ top: number; left: number; above: boolean } | null>(null);
	const show = () => {
		const box = key.current?.getBoundingClientRect();
		if (box === undefined) return;
		const above = box.bottom + 40 > window.innerHeight;
		// Centred on the (i), but kept inside the sheet: an (i) in the right column would push it past the edge.
		const sheet = key.current?.closest(".wz-others")?.getBoundingClientRect() ?? { left: 0, right: window.innerWidth };
		const half = (tip.current?.offsetWidth ?? 0) / 2;
		const centre = box.left + box.width / 2;
		const left = Math.max(sheet.left + 8 + half, Math.min(centre, sheet.right - 8 - half));
		setAt({ top: above ? box.top - 6 : box.bottom + 6, left, above });
	};
	const hide = () => setAt(null);
	return (
		<>
			<button ref={key} type="button" className="wz-info" aria-label={`About ${name}`} aria-describedby={id} onPointerEnter={show} onPointerLeave={hide} onFocus={show} onBlur={hide} onClick={show}>
				<InfoIcon />
			</button>
			<span
				ref={tip}
				id={id}
				role="tooltip"
				className="tip wz-info-tip"
				data-shown={at !== null || undefined}
				data-above={at?.above || undefined}
				style={at === null ? undefined : { top: at.top, left: at.left }}
			>
				{about}
			</span>
		</>
	);
}
