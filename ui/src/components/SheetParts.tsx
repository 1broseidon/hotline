import { type KeyboardEvent, type ReactNode, type Ref, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { InfoIcon } from "../icons";

/*
 * What the sheets over the setup wizard and the new teammate form share:
 * Hotline Agent's connect sheet and the Other agents list (Welcome.tsx
 * ConnectSheet, OthersSheet), and the new teammate's picker of one other
 * agent (TeammatePickers.tsx OtherAgentsPicker). All are drawn on
 * `.wz-others`, in one frame (`Sheet`).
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
function sheetKeys(event: KeyboardEvent<HTMLElement>, onClose: () => void): void {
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
 * A sheet over the window: the scrim, the card with its title and one lead
 * line, and the sheet's keys. A press on the scrim, Escape, or whatever key
 * the sheet's foot gives closes it. `open` false keeps it mounted but
 * hidden (the Other agents list, so a sign-in on its row goes on); `top`
 * sets it over another sheet's place; `under` says there is more below the
 * card's scroll.
 */
export function Sheet({
	label,
	lead,
	className,
	open = true,
	top = false,
	under = false,
	panelRef,
	onClose,
	children,
}: {
	label: string;
	lead: ReactNode;
	className?: string;
	open?: boolean;
	top?: boolean;
	under?: boolean;
	panelRef: Ref<HTMLDivElement>;
	onClose(): void;
	children: ReactNode;
}) {
	return createPortal(
		// biome-ignore lint/a11y/noStaticElementInteractions: a press on the scrim is the pointer's way out; the keyboard's is Escape or the foot's key.
		<div className="wz-others-scrim" hidden={!open} data-top={top ? "" : undefined} onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
			<div
				ref={panelRef}
				tabIndex={-1}
				className={className === undefined ? "wz-others" : `wz-others ${className}`}
				data-under={under || undefined}
				role="dialog"
				aria-modal={open}
				aria-label={label}
				onKeyDown={(event) => sheetKeys(event, onClose)}
			>
				<div className="wz-others-head">
					<h2 className="wz-others-title">{label}</h2>
					<p className="wz-others-lead">{lead}</p>
				</div>
				{children}
			</div>
		</div>,
		document.body,
	);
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
