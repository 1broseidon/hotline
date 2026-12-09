import { useEffect, useRef, useState } from "react";
import type { PlanUsage, PlanWindow } from "../generated/contract";
import { type PlanPool, periodName, planAsOf, planPools, resetText, usedShare, windowState, windowUse } from "../plan";

/**
 * The plan at the foot of the conversation's menu (owner's pick, 2026-12-09):
 * a row per pool, each a dial drawn as the band's gauge was (the week or
 * month the outer ring, the 5 hours the inner, an arc from twelve o'clock
 * as far round as each is used), its shares as words beside it, "5h 12%
 * Week 38%", and when the week resets under them. A pool is named over its
 * numbers when the plan has more than one. Near a limit an arc is amber and
 * its figure carries a triangle; reached, a barred circle, "full", and the
 * line under says when it is back. Nothing to open, nothing moves but an
 * arc easing to a new reading, and every row keeps its height. Shown only
 * while the teammate's login has a reading; a window whose reset has passed
 * since it was read shows no figure until it is read again, and the dials
 * draw again when a reset passes.
 */
export function PlanGauge({
	plan,
	onOpen,
}: {
	plan: PlanUsage | undefined;
	/** When the dials are first drawn, so a stale reading is read again. */
	onOpen?: (() => void) | undefined;
}) {
	const [, redraw] = useState(0);
	const now = Date.now();
	const pools = planPools(plan === undefined ? undefined : planAsOf(plan, now));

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
	const shown = pools.length > 0;
	useEffect(() => {
		if (shown) opened.current?.();
	}, [shown]);

	if (!shown) return null;
	// The 5 hours and the week on fixed columns in every row: a pool with no 5 hours keeps the first empty.
	const slots = pools.some((pool) => pool.short !== undefined);
	return (
		<section className="plan-foot" aria-label="Plan usage">
			{pools.map((pool) => (
				<Pool key={pool.key} pool={pool} slots={slots} now={now} />
			))}
		</section>
	);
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
