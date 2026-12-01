import { type CSSProperties, useEffect, useId, useRef, useState } from "react";
import type { PlanUsage, PlanWindow } from "../generated/contract";
import { gaugeLabel, gaugeWindows, nameColumn, nearLimit, paceTick, planAccount, planAsOf, resetShort, rolledOver, shortName, shownWindows, usedShare, windowName, windowNote } from "../plan";
import { Mark } from "../ui/Mark";

/** Whether the plan was left open at the menu's foot, kept across windows and restarts. */
const OPEN_KEY = "hotline.planOpen";
const leftOpen = () => {
	try {
		return localStorage.getItem(OPEN_KEY) === "1";
	} catch {
		return false;
	}
};

/**
 * The plan at the foot of the conversation's menu, as the phone's menu has
 * it: "Plan", one bar as full as the most used window, and its share, the
 * bar amber once any window is near its limit. A press opens it in place
 * (owner, 2026-12-01: no card over the menu): above the bar, in the foot
 * itself, the agent and the plan's name, then a line per window with its
 * bar, pace tick, use and reset, and under each when it resets and its
 * runway. A press again, or Escape on the key, closes it, and it stays as it
 * was left. Shown only while the teammate's login has a reading. A window
 * whose reset has passed since it was read shows no figure until it is read
 * again, and the gauge draws again when a reset passes.
 */
export function PlanGauge({
	plan,
	agent,
	mark,
	onOpen,
}: {
	plan: PlanUsage | undefined;
	/** The agent the plan is for, as the open plan's head names it. */
	agent: string;
	mark: string | null;
	/** Each time it opens, and when it is drawn already open, so a stale reading is read again. */
	onOpen?: (() => void) | undefined;
}) {
	const id = useId();
	const [open, setOpen] = useState(leftOpen);
	const [, redraw] = useState(0);
	const now = Date.now();
	const current = plan === undefined ? undefined : planAsOf(plan, now);
	const rings = gaugeWindows(current);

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
	useEffect(() => {
		if (open) opened.current?.();
	}, [open]);

	if (current === undefined || rings.length === 0) return null;
	const near = nearLimit(current);
	const set = (next: boolean) => {
		setOpen(next);
		try {
			if (next) localStorage.setItem(OPEN_KEY, "1");
			else localStorage.removeItem(OPEN_KEY);
		} catch {
			// A window that cannot keep it still opens and closes.
		}
	};
	const kind = planAccount(current);
	return (
		<div className="plan-foot" data-open={open || undefined}>
			{open && (
				<div id={id} className="plan-open" role="group" aria-label={`${agent} plan`}>
					<div className="model-head">
						<Mark id={mark} size={14} />
						<span className="model-head-name">{agent}</span>
						{kind !== "" && <span className="model-head-kind">{kind}</span>}
					</div>
					<PlanRows plan={current} />
				</div>
			)}
			<button
				type="button"
				className="control plan-bar-key"
				data-near={near ? "true" : undefined}
				aria-label={gaugeLabel(rings, now)}
				aria-expanded={open}
				aria-controls={open ? id : undefined}
				onKeyDown={(event) => {
					if (event.key === "Escape" && open) {
						event.preventDefault();
						event.stopPropagation();
						set(false);
					}
				}}
				onClick={() => set(!open)}
			>
				<PlanBar rings={rings} />
			</button>
		</div>
	);
}

/** The menu's foot: "Plan", one bar as full as the most used window, and its share. */
function PlanBar({ rings }: { rings: PlanWindow[] }) {
	const share = Math.round(Math.min(100, Math.max(0, ...rings.map(usedShare))));
	return (
		<>
			<span className="plan-bar-word">Plan</span>
			<span className="plan-bar-track" aria-hidden="true">
				<span className="plan-bar-fill" style={{ width: `${share}%` }} />
			</span>
			<span className="plan-bar-share">{share}%</span>
		</>
	);
}

/**
 * A line per window: its name, a thin bar, the use and when it resets. A
 * tick on the bar marks where use would be if spread evenly over the
 * window so far; under the line, its reset and runway. The names share one
 * column as wide as the longest, each on one line; a name too long for it
 * is shortened, whole on hover.
 */
function PlanRows({ plan }: { plan: PlanUsage }) {
	const windows = shownWindows(plan);
	if (windows.length === 0) return null;
	const now = Date.now();
	const names = windows.map(windowName);
	return (
		<div className="plan-rows" style={{ "--plan-name": `${nameColumn(names)}ch` } as CSSProperties}>
			{windows.map((window, at) => {
				const tick = rolledOver(window, now) ? undefined : paceTick(window, now);
				const note = windowNote(window, now);
				const name = names[at]!;
				const short = shortName(name);
				return (
					<div key={window.kind} className="plan-window" data-status={window.status}>
						<div className="plan-row" data-status={window.status}>
							<span className="plan-name" title={short === name ? undefined : name}>
								{short}
							</span>
							<span className="plan-bar" aria-hidden="true">
								<span className="plan-fill" style={{ width: `${usedShare(window)}%` }} />
								{tick !== undefined && <span className="plan-tick" style={{ left: `${tick}%` }} />}
							</span>
							<span className="plan-use">{window.status === "limited" ? "100%" : window.usedPercent !== undefined ? `${Math.round(window.usedPercent)}%` : "–"}</span>
							<span className="plan-reset">{window.resetsAt !== undefined ? resetShort(window.resetsAt, now) : ""}</span>
						</div>
						{note !== undefined && <div className="plan-runway">{note}</div>}
					</div>
				);
			})}
		</div>
	);
}
