import { useEffect, useRef, useState } from "react";
import type { PlanUsage, PlanWindow } from "../generated/contract";
import { meterName, meterNear, meterSpans, meterWindows, planAsOf, resetText, usedShare, windowUse } from "../plan";

/**
 * The plan at the foot of the conversation's menu (owner's pick of three
 * designs, 2026-12-01; one layout for every agent, 2026-12-09): small
 * meters, always there, nothing to open. The short windows on top, every
 * 5-hour one at any share, two to a row and a lone last one the row's
 * width; under them each week (or month) on a row of its own with when it
 * resets. Each a name, its share and a thin bar, amber once it nears its
 * limit. No agent's name, no pace, no runway: the share is enough. Shown
 * only while the teammate's login has a reading. A window whose reset has
 * passed since it was read shows no figure until it is read again, and the
 * meters draw again when a reset passes.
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
	const { short, long } = meterWindows(current);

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
	const shown = short.length + long.length > 0;
	useEffect(() => {
		if (shown) opened.current?.();
	}, [shown]);

	if (!shown) return null;
	const spans = meterSpans(short.length);
	return (
		<section className="plan-foot" aria-label="Plan usage">
			{short.length > 0 && (
				<div className="plan-meters" data-rows="short">
					{short.map((window, at) => (
						<Meter key={window.kind} window={window} now={now} span={spans[at]!} />
					))}
				</div>
			)}
			{long.length > 0 && (
				<div className="plan-meters" data-rows="long">
					{long.map((window) => (
						<Meter key={window.kind} window={window} now={now} span="full" resets />
					))}
				</div>
			)}
		</section>
	);
}

/** One meter: its name (and, on a long window's row, when it resets) and share on a line, a thin bar under them. */
function Meter({ window, now, span, resets = false }: { window: PlanWindow; now: number; span: "half" | "full"; resets?: boolean }) {
	const name = meterName(window);
	const figure = window.status === "limited" ? "100%" : window.usedPercent !== undefined ? `${Math.round(window.usedPercent)}%` : "–";
	const reset = resets && window.resetsAt !== undefined && window.resetsAt > now ? resetText(window.resetsAt, now) : undefined;
	return (
		<div
			className="plan-meter"
			data-span={span}
			data-near={meterNear(window) ? "true" : undefined}
			role="img"
			aria-label={`${name}: ${windowUse(window, now)}${reset === undefined ? "" : `, ${reset}`}`}
		>
			<span className="plan-meter-line">
				<span className="plan-meter-name">{name}</span>
				{reset !== undefined && <span className="plan-meter-reset">{reset}</span>}
				<span className="plan-meter-share">{figure}</span>
			</span>
			<span className="plan-bar-track" aria-hidden="true">
				<span className="plan-bar-fill" style={{ width: `${usedShare(window)}%` }} />
			</span>
		</div>
	);
}
