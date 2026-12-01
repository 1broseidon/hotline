import { useEffect, useRef, useState } from "react";
import type { PlanUsage, PlanWindow } from "../generated/contract";
import { meterName, meterNear, meterWindows, planAsOf, resetText, usedShare, windowUse } from "../plan";

/**
 * The plan at the foot of the conversation's menu (owner's pick of three
 * designs, 2026-12-01): small meters side by side, always there, nothing
 * to open. The week first, with its name whole, then a model's own limit
 * when the plan has one (Fable's), the 5-hour window only once it is past
 * half, each a name, its share and a thin bar, amber once it nears its
 * limit. One quiet line under them, always there, says when the week
 * resets ("Resets Dec 7"); nothing is pressed. No agent's name, no pace, no
 * runway: the share is enough. Shown only while the teammate's login has a reading. A window
 * whose reset has passed since it was read shows no figure until it is
 * read again, and the meters draw again when a reset passes.
 */
export function PlanGauge({
	plan,
	onOpen,
}: {
	plan: PlanUsage | undefined;
	/** When the meters are first drawn, so a stale reading is read again. */
	onOpen?: (() => void) | undefined;
}) {
	const [, redraw] = useState(0);
	const now = Date.now();
	const current = plan === undefined ? undefined : planAsOf(plan, now);
	const meters = meterWindows(current);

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
	const shown = meters.length > 0;
	useEffect(() => {
		if (shown) opened.current?.();
	}, [shown]);

	if (!shown) return null;
	// One line under them, always: when the plan's main window (the week) comes back.
	const main = meters[0]!;
	const reset = main.resetsAt === undefined || main.resetsAt <= now ? undefined : resetText(main.resetsAt, now);
	return (
		<div className="plan-foot" role="group" aria-label="Plan usage">
			<div className="plan-meters">
				{meters.map((window) => (
					<Meter key={window.kind} window={window} now={now} />
				))}
			</div>
			{reset !== undefined && <p className="plan-told">{`${reset[0]!.toUpperCase()}${reset.slice(1)}`}</p>}
		</div>
	);
}

/** One meter: its name and share on a line, a thin bar under them. */
function Meter({ window, now }: { window: PlanWindow; now: number }) {
	const name = meterName(window);
	const figure = window.status === "limited" ? "100%" : window.usedPercent !== undefined ? `${Math.round(window.usedPercent)}%` : "–";
	return (
		<div className="plan-meter" data-near={meterNear(window) ? "true" : undefined} role="img" aria-label={`${name}: ${windowUse(window, now)}`}>
			<span className="plan-meter-line">
				<span className="plan-meter-name">{name}</span>
				<span className="plan-meter-share">{figure}</span>
			</span>
			<span className="plan-bar-track" aria-hidden="true">
				<span className="plan-bar-fill" style={{ width: `${usedShare(window)}%` }} />
			</span>
		</div>
	);
}
