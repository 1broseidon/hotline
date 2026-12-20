import { useEffect, useLayoutEffect, useRef } from "react";

const CHOSEN = '.segment:is([aria-pressed="true"], [aria-selected="true"], [aria-checked="true"])';

/** Where the pill stands: the chosen segment's box inside its control, in the control's own pixels. */
export type PillPlace = { x: number; y: number; width: number; height: number };

/**
 * The chosen segment's box, measured from the control's padding edge. Read
 * from the layout's own rectangles, so the pill covers a segment whose width
 * is a fraction of a pixel exactly as its own fill did; divided by the
 * control's scale, so a menu growing from .94 measures the size it lands at.
 */
export function pillPlace(box: HTMLElement, chosen: HTMLElement): PillPlace {
	const outer = box.getBoundingClientRect();
	const inner = chosen.getBoundingClientRect();
	const scale = box.offsetWidth > 0 && Math.abs(outer.width - box.offsetWidth) >= 1 ? outer.width / box.offsetWidth : 1;
	return {
		x: (inner.left - outer.left) / scale - box.clientLeft,
		y: (inner.top - outer.top) / scale - box.clientTop,
		width: inner.width / scale,
		height: inner.height / scale,
	};
}

/**
 * The one pill under a segmented control's chosen segment (design.md,
 * Motion: the pill glides). It goes first inside any `.segmented`: after
 * every render of its control it finds the segment that is pressed,
 * selected or checked and goes there, sliding when the choice moved and
 * standing still on first paint, a resize or a font load. With nothing
 * chosen it hides.
 */
export function SegmentPill() {
	const pill = useRef<HTMLSpanElement>(null);
	const placed = useRef<string | null>(null);

	const place = (still: boolean) => {
		const el = pill.current;
		const box = el?.parentElement;
		if (!el || !box) return;
		const chosen = box.querySelector<HTMLElement>(CHOSEN);
		if (!chosen) {
			el.hidden = true;
			placed.current = null;
			return;
		}
		const at = pillPlace(box, chosen);
		const key = `${at.x} ${at.y} ${at.width} ${at.height}`;
		if (key === placed.current) return;
		const stand = still || placed.current === null;
		if (stand) el.setAttribute("data-still", "");
		el.hidden = false;
		el.style.transform = `translate(${at.x}px, ${at.y}px)`;
		el.style.width = `${at.width}px`;
		el.style.height = `${at.height}px`;
		placed.current = key;
		if (stand) {
			// Laid out once where it stands, so the next move glides from here.
			void el.offsetWidth;
			el.removeAttribute("data-still");
		}
	};
	const placeNow = useRef(place);
	placeNow.current = place;

	// After every render of the control: a choice made is a choice to slide to.
	useLayoutEffect(() => placeNow.current(false));

	useEffect(() => {
		const box = pill.current?.parentElement;
		if (!box) return;
		let alive = true;
		const still = () => {
			if (alive) placeNow.current(true);
		};
		const sizes = typeof ResizeObserver === "function" ? new ResizeObserver(still) : null;
		sizes?.observe(box);
		void document.fonts?.ready.then(still);
		return () => {
			alive = false;
			sizes?.disconnect();
		};
	}, []);

	return <span ref={pill} className="segment-pill" aria-hidden="true" hidden />;
}

/**
 * A short set of choices drawn as one control, the one on pressed into it:
 * the theme, what becomes of dictated words. The window's segmented look
 * (Open, Closed in an inbox) with a pressed button for each choice, so Tab
 * reaches each one, as it does a row of chips.
 */
export function Segmented<T extends string>({
	value,
	choices,
	label,
	disabled = false,
	onChange,
}: {
	value: T;
	choices: readonly { id: T; name: string; title?: string }[];
	label: string;
	disabled?: boolean;
	onChange(id: T): void;
}) {
	return (
		<fieldset className="segmented shrink-0" aria-label={label}>
			<SegmentPill />
			{choices.map((one) => (
				<button key={one.id} type="button" className="segment" aria-pressed={value === one.id} title={one.title} disabled={disabled} onClick={() => onChange(one.id)}>
					{one.name}
				</button>
			))}
		</fieldset>
	);
}
