import { useEffect, useId, useRef, useState } from "react";
import type { PlanUsage, PlanWindow } from "../generated/contract";
import { ChevronDownIcon } from "../icons";
import { gaugeWindows, type PlanPool, periodName, planAsOf, planPools, resetText, usedShare, windowState, windowUse } from "../plan";

/**
 * The plan at the foot of the conversation's menu (owner, 2026-12-09):
 * folded, one row under the Agent row, every time the menu opens: the main
 * week's ring in the icon column, "Weekly usage", the week's share at the
 * right and a chevron that opens upward. Trouble is never folded away: a
 * window near or at its limit anywhere turns the share amber with its mark
 * when it is the week, else says itself on the row's second line. Pressed,
 * the row stays where it is and the pools' dials grow above it, between it
 * and the Agent row: a dial per pool (the week or month outside, the 5
 * hours inside), its shares as words, and when it resets. Pressed again,
 * Escape, or the menu closing folds it. Shown only while the teammate's
 * login has a reading; a window whose reset has passed since it was read
 * shows no figure until it is read again, and it draws again when a reset
 * passes.
 */
export function PlanGauge({
	plan,
	onOpen,
}: {
	plan: PlanUsage | undefined;
	/** When the row is first drawn, so a stale reading is read again. */
	onOpen?: (() => void) | undefined;
}) {
	const [, redraw] = useState(0);
	const [open, setOpen] = useState(false);
	const key = useRef<HTMLButtonElement>(null);
	const dials = useId();
	const now = Date.now();
	const current = plan === undefined ? undefined : planAsOf(plan, now);
	const pools = planPools(current);

	useEffect(() => {
		const from = Date.now();
		const next = Math.min(...(plan?.windows ?? []).map((window) => window.resetsAt ?? Number.POSITIVE_INFINITY).filter((at) => at > from));
		if (!Number.isFinite(next)) return;
		// A timer's longest wait is about 24 days.
		const timer = setTimeout(() => redraw((times) => times + 1), Math.min(next - from + 1_000, 2_147_483_647));
		return () => clearTimeout(timer);
	}, [plan]);

	const opened = useRef(onOpen);
	opened.current = onOpen;
	const main = current === undefined ? undefined : gaugeWindows(current)[0];
	const shown = main !== undefined && pools.length > 0;
	useEffect(() => {
		if (shown) opened.current?.();
	}, [shown]);

	if (!shown) return null;
	// The 5 hours and the week on fixed columns in every row: a pool with no 5 hours keeps the first empty.
	const slots = pools.some((pool) => pool.short !== undefined);
	const title = `${periodName(main) === "Week" ? "Weekly" : periodName(main) === "Month" ? "Monthly" : periodName(main)} usage`;
	const trouble = troubleLine(pools, main, now);
	const state = windowState(main);
	return (
		<section
			className="plan-foot"
			aria-label="Plan usage"
			data-open={open ? "true" : undefined}
			onKeyDown={(event) => {
				// Escape folds the dials before the menu hears it.
				if (event.key !== "Escape" || !open) return;
				event.preventDefault();
				event.stopPropagation();
				setOpen(false);
				key.current?.focus();
			}}
		>
			<div className="plan-peek-body">
				<div id={dials} className="plan-peek-inner" inert={!open}>
					<div className="plan-pools">
						{pools.map((pool) => (
							<Pool key={pool.key} pool={pool} slots={slots} now={now} />
						))}
					</div>
				</div>
			</div>
			<button
				ref={key}
				type="button"
				className="menu-row plan-peek"
				aria-expanded={open}
				aria-controls={dials}
				aria-label={[`${title} ${windowUse(main, now)}`, trouble?.said].filter((part) => part !== undefined).join(", ")}
				onClick={() => setOpen((was) => !was)}
			>
				<span className="menu-row-icon">
					<svg className="plan-dial plan-peek-ring" width="26" height="26" viewBox="0 0 26 26" aria-hidden="true">
						<Ring window={main} at="outer" />
					</svg>
				</span>
				<span className="menu-row-words">
					<span className="menu-row-title">{title}</span>
					{trouble !== undefined && (
						<span className="menu-row-under plan-peek-trouble" data-state={trouble.state}>
							{trouble.state === "reached" ? <FullMark /> : <NearMark />}
							{trouble.words}
						</span>
					)}
				</span>
				<span className="plan-peek-share" data-state={state}>
					{figure(main)}
					{state === "reached" ? <FullMark /> : state === "near" ? <NearMark /> : null}
				</span>
				<ChevronDownIcon className="model-page-chevron plan-peek-chevron" />
			</button>
		</section>
	);
}

/**
 * What the folded row says of trouble beyond the week's own share: a
 * window refused first, then one near its limit, by its pool's name when
 * the plan has several ("Claude/GPT week 86%", "5h full · back 11:58am");
 * the week refused says when it is back. None when nothing is near.
 */
function troubleLine(pools: PlanPool[], main: PlanWindow, now: number): { state: "near" | "reached"; words: string; said: string } | undefined {
	const named = (pool: PlanPool, window: PlanWindow) => (pool.name === undefined ? periodName(window) : `${pool.name} ${periodName(window).toLowerCase()}`);
	const all = pools.flatMap((pool) => [pool.short, pool.long].filter((window): window is PlanWindow => window !== undefined).map((window) => ({ pool, window })));
	const others = all.filter(({ window }) => window !== main);
	const reached = others.find(({ window }) => windowState(window) === "reached");
	if (reached !== undefined) {
		const back = resetWhen(reached.window, now);
		const words = `${named(reached.pool, reached.window)} full${back === undefined ? "" : ` · back ${back}`}`;
		return { state: "reached", words, said: words.replace(" · ", ", ") };
	}
	const near = others.find(({ window }) => windowState(window) === "near");
	if (near !== undefined) {
		const words = `${named(near.pool, near.window)} ${figure(near.window)}`;
		return { state: "near", words, said: `${words}, near its limit` };
	}
	if (windowState(main) === "reached") {
		const back = resetWhen(main, now);
		if (back !== undefined) return { state: "reached", words: `Back ${back}`, said: `back ${back}` };
	}
	return undefined;
}

/** When a window resets, without the word: "9pm", "Sat 9am", "Dec 14"; none once it has passed. */
function resetWhen(window: PlanWindow | undefined, now: number): string | undefined {
	if (window?.resetsAt === undefined || window.resetsAt <= now) return undefined;
	return resetText(window.resetsAt, now).replace(/^resets /, "");
}

/** A window's share as its figure: "38%", "full" once refused, a dash until read again. */
function figure(window: PlanWindow): string {
	if (window.status === "limited") return "full";
	return window.usedPercent === undefined ? "–" : `${Math.round(window.usedPercent)}%`;
}

/** One pool: its dial, its name when the plan has several, its shares, and when it resets or is back. */
function Pool({ pool, slots, now }: { pool: PlanPool; slots: boolean; now: number }) {
	const windows = [pool.short, pool.long].filter((window): window is PlanWindow => window !== undefined);
	const stuck = windows.find((window) => windowState(window) === "reached");
	const back = stuck === undefined ? undefined : resetWhen(stuck, now);
	const resets = resetWhen(pool.long, now) ?? resetWhen(pool.short, now);
	// Nothing used and no reset to say: the window has not started (agy's not-started groups reset at the epoch).
	const unstarted = (pool.long ?? pool.short)?.usedPercent === 0 && (pool.long ?? pool.short)?.resetsAt === undefined;
	const told =
		stuck !== undefined
			? back === undefined
				? undefined
				: `${periodName(stuck)} back ${back}`
			: resets !== undefined
				? `Resets ${resets}`
				: unstarted
					? "No usage yet"
					: undefined;
	// A pool with no 5 hours, among pools that have them, is named in that first column, so its week stands where theirs do.
	const nameInSlot = slots && pool.short === undefined && pool.name !== undefined;
	const said = [
		...(pool.name === undefined ? [] : [pool.name]),
		...windows.map((window) => `${periodName(window)} ${windowUse(window, now)}`),
		...(told === undefined ? [] : [told.toLowerCase()]),
	].join(", ");
	const cell = (window: PlanWindow) => (
		<span key={window.kind} className="plan-pool-figure" data-state={windowState(window)}>
			<span className="plan-pool-period">{periodName(window)}</span>
			<span className="plan-pool-share">{figure(window)}</span>
			{/* After the figure, so every window's name keeps its column. */}
			{windowState(window) === "reached" ? <FullMark /> : windowState(window) === "near" ? <NearMark /> : null}
		</span>
	);
	return (
		<div className="plan-pool" role="img" aria-label={said} data-named={pool.name === undefined ? undefined : "true"}>
			<Dial outer={pool.long ?? pool.short} inner={pool.long === undefined ? undefined : pool.short} />
			<span className="plan-pool-words" aria-hidden="true">
				{pool.name !== undefined && !nameInSlot && <span className="plan-pool-name">{pool.name}</span>}
				<span className="plan-pool-figures" data-slots={slots ? "two" : "one"}>
					{nameInSlot ? <span className="plan-pool-slot-name">{pool.name}</span> : slots && pool.short === undefined ? <span className="plan-pool-figure" data-empty="" /> : null}
					{windows.map(cell)}
				</span>
				{/* Always there, a space when there is nothing to say, so a reading never moves the rows. */}
				<span className="plan-pool-told">{told ?? "\u00a0"}</span>
			</span>
		</div>
	);
}

/** The rings on a 26px face (design pass, 2026-12-09): the outer (week) 2.25 wide, a clear 2.5, the inner (5 hours) 1.75. */
const RINGS = { outer: { radius: 11.875, width: 2.25 }, inner: { radius: 7.375, width: 1.75 } } as const;

/** The shortest arc drawn for any use at all, so 1% still shows without passing for more. */
const LEAST_ARC = 1.5;

/** The dial: the outer ring and, when the pool has both, the inner, each over a faint track. */
function Dial({ outer, inner }: { outer: PlanWindow | undefined; inner: PlanWindow | undefined }) {
	return (
		<svg className="plan-dial" width="26" height="26" viewBox="0 0 26 26" aria-hidden="true">
			{outer !== undefined && <Ring window={outer} at="outer" />}
			{inner !== undefined && <Ring window={inner} at="inner" />}
		</svg>
	);
}

/** One ring: a flat-ended arc from twelve o'clock exactly as far round as the window is used, amber near or at its limit. */
function Ring({ window, at }: { window: PlanWindow; at: "outer" | "inner" }) {
	const { radius, width } = RINGS[at];
	const around = 2 * Math.PI * radius;
	const share = usedShare(window) / 100;
	const arc = share > 0 ? Math.min(around, Math.max(LEAST_ARC, around * share)) : 0;
	return (
		<g data-ring={periodName(window)} data-at={at} data-state={windowState(window)}>
			<circle className="plan-dial-track" cx="13" cy="13" r={radius} strokeWidth={width} />
			<circle
				className="plan-dial-arc"
				cx="13"
				cy="13"
				r={radius}
				strokeWidth={width}
				strokeLinecap="butt"
				strokeDasharray={`${arc} ${around}`}
				data-used={Math.round(share * 100)}
				// None used: no arc at all.
				opacity={share > 0 ? undefined : 0}
				transform="rotate(-90 13 13)"
			/>
		</g>
	);
}

/** Near its limit: a small triangle with a bar, so it is said by shape as well as colour. */
function NearMark() {
	return (
		<svg className="plan-pool-mark" data-mark="near" viewBox="0 0 12 12" aria-hidden="true">
			<path d="M6 1.5 11 10.5H1z" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinejoin="round" />
			<path d="M6 5v2.4" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
			<circle cx="6" cy="9" r="0.7" fill="currentColor" />
		</svg>
	);
}

/** Reached: a circle with a bar across. */
function FullMark() {
	return (
		<svg className="plan-pool-mark" data-mark="reached" viewBox="0 0 12 12" aria-hidden="true">
			<circle cx="6" cy="6" r="4.6" fill="none" stroke="currentColor" strokeWidth="1.3" />
			<path d="M3.4 8.6 8.6 3.4" stroke="currentColor" strokeWidth="1.3" />
		</svg>
	);
}
