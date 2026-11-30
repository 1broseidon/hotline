import { WarningIcon } from "../../icons";
import type { RefusalBlock } from "../../tapeRows";

const clock = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });
const dated = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });

/** From one time to another: "6:34 – 7:48 PM", with the dates when they are not one day. */
export function spanText(from: number, to: number): string {
	const sameDay = new Date(from).toDateString() === new Date(to).toDateString();
	const format = sameDay ? clock : dated;
	return format.format(from) === format.format(to) ? format.format(from) : format.formatRange(from, to);
}

/** What the line says after "Couldn't answer": the reason, then how many times and when, for more than one. */
export function refusalSaid(refusal: Pick<RefusalBlock, "reason" | "count" | "ts" | "last">): string {
	return [refusal.reason, refusal.count > 1 ? `${refusal.count} times, ${spanText(refusal.ts, refusal.last)}` : undefined]
		.filter((part): part is string => part !== undefined)
		.join(" · ");
}

/**
 * Turns the agent refused, as the conversation's one quiet line for a turn
 * that failed (ErrorCard's `error-line`, as a usage limit on any other
 * teammate is): "Couldn't answer", the refusal's own reason, and, for a run
 * of them, how many and when. The whole message is behind a press only when
 * it says more than the line does.
 */
export function RefusalLine({ refusal }: { refusal: RefusalBlock }) {
	const said = refusalSaid(refusal);
	const head = (
		<>
			<WarningIcon className="error-line-mark" />
			<span className="error-line-title">Couldn't answer</span>
			{said !== "" && <span className="error-line-said min-w-0 truncate selectable">{said}</span>}
		</>
	);
	if (refusal.detail === undefined)
		return (
			<p className="error-line" data-kind="refusal">
				<span className="error-line-row">{head}</span>
			</p>
		);
	return (
		<details className="error-line" data-kind="refusal" aria-label="Couldn't answer">
			<summary>{head}</summary>
			<p className="selectable mt-2 whitespace-pre-wrap break-words text-xs text-ink-2" style={{ overflowWrap: "anywhere" }}>
				{refusal.detail}
			</p>
		</details>
	);
}
