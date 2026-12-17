/**
 * How the status pill's words change (owner, 2026-12-16, variant C of the
 * activity pill mock): the pill's width eases to the new words, the old
 * words fade out as the new fade in, and one sweep of light crosses the new
 * words, left to right, once. Then nothing moves until the words change
 * again. With reduced motion the words just change. Times are ms from the
 * change; the pill's first showing and its going keep their own fades.
 */
export const WORD_MOTION = {
	/** The pill's width, on --ease-out. */
	widthMs: 280,
	/** The old words out: --dur-press. */
	outMs: 90,
	/** The new words in, starting as the old are mostly gone. */
	inDelayMs: 70,
	inMs: 180,
	/** One sweep across the new words, on --ease-in-out, begun once they show. */
	sweepDelayMs: 120,
	sweepMs: 650,
} as const;

/** What one change of words moves. */
export type WordStep = {
	/** The pill's width eases from where it stands to the new words'. */
	width: boolean;
	/** The old words fade out from this opacity, the one they had when the change came; undefined, there are none drawn to fade. */
	out: number | undefined;
	/** The new words fade in. */
	in: boolean;
	/** One sweep of light crosses the new words. */
	sweep: boolean;
};

/**
 * One change of drawn words, `was` to `now` ("" is the mark alone). `shown`
 * is how far in the old words had faded when the change came (1 once they
 * had settled), so a change that lands mid-change fades the old words out
 * from where they stand and starts its own one sweep, never a second on top.
 * Amber words (`sweeps` false) are not swept: the sweep is drawn in the ink.
 * Undefined when nothing is to move.
 */
export function wordStep(was: string, now: string, { reduced, sweeps, shown = 1 }: { reduced: boolean; sweeps: boolean; shown?: number }): WordStep | undefined {
	if (was === now || reduced) return undefined;
	return {
		width: true,
		out: was === "" ? undefined : Math.min(1, Math.max(0, shown)),
		in: now !== "",
		sweep: now !== "" && sweeps,
	};
}

/** When, after the change, everything a step moves stands still again. */
export function stillAfter(step: WordStep | undefined): number {
	if (step === undefined) return 0;
	const m = WORD_MOTION;
	return Math.max(step.width ? m.widthMs : 0, step.out === undefined ? 0 : m.outMs, step.in ? m.inDelayMs + m.inMs : 0, step.sweep ? m.sweepDelayMs + m.sweepMs : 0);
}
